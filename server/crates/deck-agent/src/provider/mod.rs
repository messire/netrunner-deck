//! The seam to a provider's program (ADR 0018).
//!
//! Everything behind the host reads Claude's stream-json: that stays the
//! vocabulary inside ("rows"). An [`Adapter`] translates and does no I/O of
//! its own; the host keeps the process, its pipes, the epoch, the backlog,
//! `Sends`, handover and upgrade. Claude's adapter is the identity.
//!
//! What a translator makes of any program, in rows: `deck_host running`,
//! the `control_response` to [`crate::INIT_REQUEST_ID`] with `account.email`
//! (the account the *program* uses), `system/init` once a turn, at its start,
//! before the echo of its first message, and never when the program starts
//! (whoever reads it takes a turn to run, which a restart would go on with),
//! the echo of a message once it is taken (its row with `isReplay: true`),
//! text deltas, `assistant`, `tool_result {is_error}`, `can_use_tool`, `rate_limit_event`, and exactly one `result` a turn with
//! [`OUTCOME`] and [`REFUSED_TOOLS`].
//!
//! ICE keeps its rules: tools are named `Bash`, `PowerShell`, `Read`,
//! `Write`, `mcp__...`; any other is `other__<name>` and gets `ask`.

pub mod asks;
pub mod catalog;
pub mod claude;
pub mod codex;
pub mod demo;
pub mod gemini;
pub mod session;

use std::collections::BTreeMap;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};
use serde_json::Value;

pub const CLAUDE: &str = "claude";
pub const CODEX: &str = "codex";
pub const GEMINI: &str = "gemini";
pub const DEMO: &str = "demo";

/// The field of a `result` row with its [`Outcome`].
pub const OUTCOME: &str = "deck_outcome";
/// The field of a `result` row with the names of the tools that were refused
/// in the turn: such a turn is no proof that a task is done.
pub const REFUSED_TOOLS: &str = "refused_tools";

/// One provider's program, spoken to by lines.
pub trait Adapter: Send {
    /// Version, login, billing, models. Never a turn.
    fn probe(&self, env: &ProbeEnv) -> Probe;
    /// What to start, and the first lines for its input.
    fn launch(&mut self, start: &Start) -> Result<Launch, Refusal>;
    fn op(&mut self, op: &Op) -> Result<Step, Refusal>;
    /// One line the program wrote.
    fn line(&mut self, line: &str) -> Step;
    /// The program is gone. A turn that was going on gets its `result`.
    fn ended(&mut self, code: Option<i32>) -> Step;
}

/// What the host does next, in this order.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Step {
    /// Lines for the program's input, without the line's end.
    pub write: Vec<String>,
    /// Rows for the backlog, one JSON object each. Text, so that Claude's own
    /// lines go on byte for byte.
    pub rows: Vec<String>,
    /// Tool calls the program waits for: the host puts each to
    /// `deck.guard.check` and answers with [`Op::Answer`].
    pub calls: Vec<Call>,
}

/// A tool call the provider asks about before it runs.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Call {
    pub id: String,
    /// The tool by ICE's name for it.
    pub tool: String,
    pub input: Value,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cwd: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Op {
    /// A message. `id`: its uuid, which the echo names; `row`: Claude's
    /// `user` line for it, images included.
    Say {
        id: String,
        row: String,
    },
    Interrupt {
        id: String,
    },
    /// The answer to a [`Call`], or to a card (`can_use_tool`).
    Answer {
        call: String,
        answer: Answer,
    },
    Model(String),
    /// The permission mode, by Claude's name.
    Mode(String),
    /// Any other control line of Claude's; the others refuse what they lack.
    Control(String),
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "answer", rename_all = "snake_case")]
pub enum Answer {
    /// `input`: as the user changed it.
    Allow {
        input: Option<Value>,
    },
    Deny {
        why: String,
    },
}

/// Which conversation the program opens. `id` is Deck's, `native` the
/// provider's own; Claude's are the same.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Session {
    New {
        id: String,
    },
    Resume {
        id: String,
        native: String,
    },
    /// Cut back to the message with this uuid.
    ResumeAt {
        id: String,
        native: String,
        at: String,
    },
}

#[derive(Debug, Clone, PartialEq)]
pub struct Start {
    pub session: Session,
    pub cwd: PathBuf,
    pub model: Option<String>,
    pub mode: Option<String>,
    /// The folder with this account's login (`CODEX_HOME`); `None`: the machine's.
    pub home: Option<PathBuf>,
    /// The program, when the user named one (`providers.json`).
    pub program: Option<PathBuf>,
    /// Text for the end of the system prompt.
    pub prompt: Option<String>,
    /// The settings file with ICE's hook. Claude does not start without one.
    pub settings: Option<PathBuf>,
    /// The session works under a data class: what cannot be asked about or
    /// switched off, and read back, is a refusal.
    pub bound: bool,
    /// What the attempt gets of the harness; `None`: all, as ever.
    pub kit: Option<KitFiles>,
    /// Arguments that were given to the host for the program, handed through.
    pub args: Vec<String>,
}

/// A kit as a program takes it: files the server wrote for one attempt.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct KitFiles {
    pub plugin_dirs: Vec<PathBuf>,
    pub mcp_config: Option<PathBuf>,
    /// Skills that are there and stay out of the context.
    pub skills_off: Vec<String>,
    /// For a provider that takes text instead of files.
    pub instructions: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Launch {
    pub program: PathBuf,
    pub args: Vec<String>,
    /// `None`: this variable is taken out.
    pub env: Vec<(String, Option<String>)>,
    /// Written before the start, for the user alone.
    pub files: Vec<(PathBuf, String)>,
    /// The first lines: only what names the account. Under a data class no
    /// message is written before that reply came.
    pub lines: Vec<String>,
}

/// What an adapter may do while it looks: run its program, by the host's hand.
pub struct ProbeEnv<'a> {
    pub program: PathBuf,
    pub home: Option<PathBuf>,
    pub now_ms: u64,
    pub run: &'a dyn Fn(&Ask) -> Result<Ran, String>,
}
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Ask {
    pub args: Vec<String>,
    /// Lines for its input; it is ended when `until` answers came.
    pub lines: Vec<String>,
    pub until: usize,
    pub within_ms: u64,
}
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Ran {
    pub code: Option<i32>,
    pub out: String,
    pub err: String,
}

/// What is known of a provider here. What was not found out is `unknown`,
/// and that is never a yes.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Probe {
    pub installed: bool,
    pub version: Option<String>,
    pub support: Able,
    pub signed_in: Able,
    /// The e-mail or name the program itself gives, to find the account by.
    /// Not kept anywhere.
    #[serde(skip)]
    pub login: Option<String>,
    pub billing: Billing,
    /// Why billing is what it is.
    pub billing_why: Option<String>,
    pub limit: Limit,
    pub models: Vec<Model>,
    pub can: Abilities,
    pub at_ms: u64,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "is", rename_all = "snake_case")]
pub enum Able {
    Yes,
    No {
        why: String,
    },
    #[default]
    Unknown,
}

/// What a provider's program can do. A missing one refuses the operation and
/// drops the model in the router, in the same words.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Ability {
    /// Asks before every call that changes something.
    Approvals,
    Interrupt,
    /// Takes a message while a turn goes on.
    Steer,
    Resume,
    Rewind,
    /// Another model in the same session.
    Model,
    /// Permission modes.
    Mode,
    Images,
    /// Tells its tokens.
    Usage,
    /// Tells its limits and when they are over.
    Limits,
    /// Everything it does can be asked about or switched off, and read back:
    /// without this no work under a data class.
    Bound,
    /// Takes a kit instead of the whole harness.
    Kit,
}

impl Ability {
    pub fn word(self) -> &'static str {
        match self {
            Ability::Approvals => "asking before a call",
            Ability::Interrupt => "an interrupt",
            Ability::Steer => "a message during a turn",
            Ability::Resume => "going on with a session",
            Ability::Rewind => "going back in a session",
            Ability::Model => "another model in a session",
            Ability::Mode => "permission modes",
            Ability::Images => "images",
            Ability::Usage => "telling its tokens",
            Ability::Limits => "telling its limits",
            Ability::Bound => "work under a data class",
            Ability::Kit => "a kit of its own",
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Abilities(pub BTreeMap<Ability, Able>);

impl Abilities {
    pub fn of(all: impl IntoIterator<Item = (Ability, Able)>) -> Abilities {
        Abilities(all.into_iter().collect())
    }
    pub fn get(&self, a: Ability) -> Able {
        self.0.get(&a).cloned().unwrap_or_default()
    }
    /// The refusal for an operation that needs it.
    pub fn need(&self, provider: &str, a: Ability) -> Result<(), Refusal> {
        let why = match self.get(a) {
            Able::Yes => return Ok(()),
            Able::No { why } => why,
            Able::Unknown => "not known here".into(),
        };
        Err(Refusal {
            code: RefusalCode::Unsupported,
            message: format!("{provider} has no {}: {why}", a.word()),
        })
    }
}

/// Who pays for what runs by itself. Claude is exempt: a signed-in account is
/// `confirmed`, and the screen says that extra usage is not known.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Billing {
    /// A subscription, and nothing beyond it.
    Confirmed,
    /// Costs nothing.
    Local,
    #[default]
    Unknown,
    /// A key, or overage that is on.
    Refused,
}

impl Billing {
    /// May work start without a person? A person may write in any case.
    pub fn automation(self) -> bool {
        matches!(self, Billing::Confirmed | Billing::Local)
    }
}

/// Three words, never two: what is not known is not used up.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "is", rename_all = "snake_case")]
pub enum Limit {
    HasRoom,
    UsedUp {
        until_ms: Option<u64>,
    },
    #[default]
    NotKnown,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Model {
    pub id: String,
    pub title: String,
    /// Tokens of context; `None`: not known.
    pub context: Option<u64>,
    pub images: bool,
    /// What it takes when none is named.
    pub usual: bool,
}

/// How a turn ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Outcome {
    Completed,
    Failed,
    Interrupted,
    Limit,
    Auth,
    /// Nobody knows how: the program went in the middle of it.
    Lost,
}

impl Outcome {
    /// Of a `result` row; `None`: another row, or one from before.
    pub fn of(row: &Value) -> Option<Outcome> {
        serde_json::from_value(row.get(OUTCOME)?.clone()).ok()
    }
}

/// Why a provider did not do it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "fault", rename_all = "snake_case")]
pub enum Fault {
    Limit {
        until_ms: Option<u64>,
    },
    Auth,
    /// This account may not have this model or feature.
    Denied,
    Overloaded,
    Network,
    Protocol,
    Lost,
}

impl Fault {
    /// Only these go through today's retry; they change neither account nor model.
    pub fn retries(&self) -> bool {
        matches!(self, Fault::Overloaded | Fault::Network)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RefusalCode {
    /// The provider has not got it.
    Unsupported,
    /// No program, or none of a version that was tried.
    Version,
    Login,
    Billing,
    /// A class, and something that cannot be asked about.
    Policy,
    /// The program said something else than was asked for.
    Protocol,
}

/// Nothing was started or sent.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Refusal {
    pub code: RefusalCode,
    pub message: String,
}

/// The first row of `<data>/sessions/<session>.jsonl`, where the final rows of
/// other providers' sessions are kept in the shape of a transcript.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SessionHead {
    /// Always `deck_session`.
    #[serde(rename = "type")]
    pub kind: String,
    pub provider: String,
    pub native: String,
    /// `<provider>:<uuid>`
    pub account: Option<String>,
    pub cwd: String,
    pub model: Option<String>,
}

/// The numbers of a version, wherever they stand in what a program says of itself.
pub fn numbers(version: &str) -> Option<[u64; 3]> {
    let from = version.find(|c: char| c.is_ascii_digit())?;
    let mut parts = version[from..]
        .split(|c: char| !c.is_ascii_digit())
        .map(|p| p.parse().ok());
    let mut next = || parts.next().flatten();
    Some([next()?, next().unwrap_or(0), next().unwrap_or(0)])
}

/// Is a version one that was tried? Older than `least`: no. Another major than
/// the fixtures are of: not known. Claude is never asked this.
pub fn tried(version: Option<&str>, least: [u64; 3]) -> Able {
    match version.and_then(numbers) {
        None => Able::Unknown,
        Some(v) if v < least => Able::No {
            why: format!(
                "it needs at least version {}.{}.{}",
                least[0], least[1], least[2]
            ),
        },
        Some(v) if v[0] > least[0] => Able::Unknown,
        Some(_) => Able::Yes,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_is_not_known_is_never_a_yes() {
        let can = Abilities::of([(Ability::Resume, Able::Yes)]);
        assert!(can.need(DEMO, Ability::Resume).is_ok());
        let no = can.need(DEMO, Ability::Bound).unwrap_err();
        assert_eq!(no.code, RefusalCode::Unsupported);
        assert_eq!(
            no.message,
            "demo has no work under a data class: not known here"
        );
        assert!(!Billing::default().automation());
        assert_eq!(Limit::default(), Limit::NotKnown);
    }

    #[test]
    fn a_version_is_tried_older_or_not_known() {
        let least = [0, 180, 0];
        assert_eq!(tried(Some("codex-cli 0.180.1"), least), Able::Yes);
        assert!(matches!(
            tried(Some("rust-v0.99.0"), least),
            Able::No { .. }
        ));
        assert_eq!(tried(Some("1.0.0"), least), Able::Unknown);
        assert_eq!(tried(None, least), Able::Unknown);
    }
}
