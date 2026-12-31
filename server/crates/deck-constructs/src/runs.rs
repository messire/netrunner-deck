//! Who runs. Every run of a bot has an id, for its records, and a token, by
//! which the server knows whose call, session or new bot it has before it.
//! The token stands in the run's environment inside the mark `sandbox::sweep`
//! looks for, and in `runs.json` as long as the run lives: what that file
//! still holds at the start of the server was cut. It says who speaks; it
//! keeps nobody out.

use std::hash::{BuildHasher, Hasher};
use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::ran::Why;

pub(crate) const FILE: &str = "runs.json";
/// So many runs without an end are told to the next one.
const CUTS_KEPT: usize = 20;

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct RunRef {
    pub bot: String,
    pub version: u32,
    #[serde(default)]
    pub task: Option<String>,
    pub run: String,
    /// Empty where only the owner is noted: a session or a bot the run made.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub token: String,
}

impl RunRef {
    pub(crate) fn mark(&self, root: &Path) -> String {
        mark(root, &self.bot, &self.run, &self.token)
    }
    /// As it is noted with what the run made.
    pub fn owner(&self) -> RunRef {
        RunRef {
            token: String::new(),
            ..self.clone()
        }
    }
}

/// What a session of Claude Code says about itself while it runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Sign<'a> {
    /// The process that leads its group.
    Started(u32),
    /// It said something, whatever it was.
    Heard,
    /// It has all it needs and works: from now on it may have done something.
    Working,
    /// What it has at hand (`profile::verdict`), by its own first word: known
    /// before it works, and only of a harness of its own.
    Has(&'a serde_json::Value),
    /// `init` as it came, of any session: what is at hand and which of it the
    /// bot's own words name.
    Init(&'a serde_json::Value),
    /// What it called (`profile::used`): `Read`, or `skill/NAME`, `agent/NAME`,
    /// `mcp/NAME`. Once for every call, names only.
    Used(&'a str),
    /// What it cost (`{ai, usd, in, out, ...}`), also when it ended on an error.
    Cost(&'a serde_json::Value),
    /// Its last words. All it started is still there, and goes once this
    /// call is back.
    Said(&'a str),
}

/// A name nobody guesses (128 bits). The seed of the standard library's maps
/// comes from the system on every platform.
pub fn random() -> String {
    let part = || {
        let mut h = std::hash::RandomState::new().build_hasher();
        h.write_u128(
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |d| d.as_nanos()),
        );
        h.finish()
    };
    format!("{:016x}{:016x}", part(), part())
}

/// `root` is the folder of the bots: its marks are swept when it is opened.
pub fn mark(root: &Path, who: &str, run: &str, token: &str) -> String {
    format!("{}:{who}:{run}:{token};", root.display())
}

/// The bot, the run and the token of a mark.
fn read(mark: &str) -> Option<(&str, &str, &str)> {
    let mut parts = mark.strip_suffix(';')?.rsplit(':');
    let (token, run, bot) = (parts.next()?, parts.next()?, parts.next()?);
    (token.len() == 32 && bot.starts_with("bot-")).then_some((bot, run, token))
}

/// The bot and the token of the run this process belongs to.
pub fn here() -> Option<(String, String)> {
    let mark = std::env::var(crate::run::MARK_ENV).ok()?;
    read(&mark).map(|(b, _, t)| (b.into(), t.into()))
}

/// The same with the run's name, for what is written down while no server is
/// there to ask. Its task and version only the server knows.
pub fn whose() -> Option<RunRef> {
    let mark = std::env::var(crate::run::MARK_ENV).ok()?;
    read(&mark).map(|(bot, run, token)| RunRef {
        bot: bot.into(),
        run: run.into(),
        token: token.into(),
        ..Default::default()
    })
}

/// A whole Claude Code that goes on. Programs are not written down: what they
/// do is with their event, and their mark is enough to find them.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub(crate) struct Open {
    #[serde(flatten)]
    pub who: RunRef,
    pub since_ms: u64,
    /// Where no mark can be looked for (macOS), its process group is ended by
    /// these two: a number alone may be another's by now.
    #[serde(default)]
    pub pid: Option<u32>,
    #[serde(default)]
    pub born: Option<u64>,
    /// For `ran`, should this server not see its end.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub why: Option<Why>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub again: bool,
}

/// A session that ended without its last words.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub(crate) struct Cut {
    pub run: String,
    #[serde(default)]
    pub task: Option<String>,
    pub since_ms: u64,
    pub at_ms: u64,
    pub why: String,
}

#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct Runs {
    pub open: Vec<Open>,
    pub cut: Vec<Cut>,
}

impl Runs {
    /// What an earlier life of the server left: none of it goes on. One that
    /// `handed` its last words over stays open until its bot knows them too
    /// (`Engine::finish`). Those that were cut.
    pub fn left(&mut self, now: u64, handed: impl Fn(&RunRef) -> bool) -> Vec<Open> {
        let mut cut = Vec::new();
        for o in std::mem::take(&mut self.open) {
            if let (Some(pid), Some(born)) = (o.pid, o.born) {
                crate::sandbox::end_left(pid, born);
            }
            if handed(&o.who) {
                self.open.push(o);
                continue;
            }
            self.cut(&o.who, o.since_ms, now, "the server went down".into());
            cut.push(o);
        }
        cut
    }

    pub fn cut(&mut self, who: &RunRef, since_ms: u64, at_ms: u64, why: String) {
        self.cut.push(Cut {
            run: who.run.clone(),
            task: who.task.clone(),
            since_ms,
            at_ms,
            why,
        });
        let over = self.cut.len().saturating_sub(CUTS_KEPT);
        self.cut.drain(..over);
    }

    /// What the next session of the same work has to know.
    pub fn told(&self, task: Option<&str>) -> Option<String> {
        let last = self.cut.iter().rfind(|c| c.task.as_deref() == task)?;
        let at = |ms: u64| {
            i64::try_from(ms)
                .ok()
                .and_then(|ms| jiff::Timestamp::from_millisecond(ms).ok())
                .map_or(String::new(), |t| t.to_string())
        };
        Some(format!(
            "The session before you (run {}, started {}) was cut off at {} before it could say what it did: {}. \
What it had begun may be done or not. Look at the target itself before you write anything there; what you cannot tell, \
leave as it is and say so.",
            last.run,
            at(last.since_ms),
            at(last.at_ms),
            last.why
        ))
    }

    /// A session of the same work came to its end: it dealt with that.
    pub fn told_and_done(&mut self, task: Option<&str>) {
        self.cut.retain(|c| c.task.as_deref() != task);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_token_is_found_in_a_mark_whatever_the_folder_is_called() {
        let token = random();
        let who = RunRef {
            bot: "bot-1a".into(),
            run: "18f.3".into(),
            token: token.clone(),
            ..Default::default()
        };
        for root in ["/run/user/1/deck/constructs", r"C:\Users\x: y\constructs"] {
            let m = who.mark(Path::new(root));
            assert_eq!(read(&m), Some(("bot-1a", "18f.3", token.as_str())));
        }
        // A question of a plugin, and the marks of a server before this one.
        assert_eq!(read(&mark(Path::new("/x"), "ask", "-", &token)), None);
        assert_eq!(read("/x:bot-1a:7;"), None);
        assert_ne!(random(), random());
    }

    #[test]
    fn a_cut_session_is_told_to_the_next_one_of_the_same_work_only() {
        let who = |task: Option<&str>| RunRef {
            run: "r1".into(),
            task: task.map(Into::into),
            ..Default::default()
        };
        let mut runs = Runs::default();
        runs.cut(&who(Some("T-1")), 0, 1000, "the server went down".into());
        assert_eq!(runs.told(None), None);
        assert_eq!(runs.told(Some("T-2")), None);
        let text = runs.told(Some("T-1")).unwrap();
        assert!(text.contains("the server went down") && text.contains("1970-01-01T00:00:01Z"));
        runs.told_and_done(Some("T-1"));
        assert_eq!(runs.told(Some("T-1")), None);
    }
}
