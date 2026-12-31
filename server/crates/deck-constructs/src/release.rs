//! What another build of deck-server can read of the bots, as far as its
//! manifest tells: whoever installs one asks here what has to happen first.

use serde::Deserialize;
use serde_json::{json, Value};

use crate::spec::{Spec, CONTRACT, NEWEST};

/// The first release that knows `work.agent.workspace`.
const WHOLE_SINCE: &str = "0.26.0-preview.8";
/// None before this one knows `work.agent.harness`: it refuses the bot.
const HARNESS_SINCE: &str = "0.26.0-preview.25";

/// The numbers, whether it is a release, and the parts of its suffix.
type Key = ([u64; 3], bool, Vec<(bool, u64, String)>);

/// `1.2.3-preview.4` as something that compares the SemVer way: a
/// pre-release comes before its release, numbers compare as numbers.
fn version_key(v: &str) -> Option<Key> {
    let v = v.trim().trim_start_matches('v');
    let v = v.split('+').next().unwrap_or(v);
    let (core, pre) = v.split_once('-').unwrap_or((v, ""));
    let numbers: Vec<u64> = core
        .split('.')
        .map(str::parse)
        .collect::<Result<_, _>>()
        .ok()?;
    let parts = pre
        .split('.')
        .filter(|p| !p.is_empty())
        .map(|p| match p.parse::<u64>() {
            Ok(n) => (false, n, String::new()),
            Err(_) => (true, 0, p.to_string()),
        })
        .collect();
    Some((numbers.try_into().ok()?, pre.is_empty(), parts))
}

pub fn is_older(version: &str, than: &str) -> bool {
    matches!((version_key(version), version_key(than)), (Some(a), Some(b)) if a < b)
}

/// A build as its manifest names it. One that names no contract is from
/// before there was a second one.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Target {
    #[serde(default)]
    pub version: String,
    #[serde(default = "first", rename = "bot_contract")]
    pub contract: u32,
}

fn first() -> u32 {
    CONTRACT
}

impl Target {
    /// Do the bots have to be made ready for it? Preview goes on to a higher
    /// version also with older code, so the version does not say.
    pub fn reads_less(&self) -> bool {
        self.contract < NEWEST
    }

    pub(crate) fn reads(&self, spec: &Spec) -> bool {
        let since = spec.whole().map(|(a, _)| match a.harness {
            Some(_) => HARNESS_SINCE,
            None => WHOLE_SINCE,
        });
        spec.contract <= self.contract && since.is_none_or(|v| !is_older(&self.version, v))
    }
}

/// What the server that still runs said to `update.back`.
#[derive(Debug, PartialEq)]
pub enum Ready {
    /// The build can come. What is to be told of the bots; `Null`: nothing.
    Yes(Value),
    /// The bots are not open: maybe in a moment, else the build comes all the
    /// same, for it may be the way out.
    Closed(String),
    No(String),
}

/// `reply`: `None` when no server runs.
pub fn ready(reply: Option<&Value>) -> Ready {
    let Some(reply) = reply else {
        return Ready::Yes(Value::Null);
    };
    let e = &reply["error"];
    let why = e["message"].as_str().unwrap_or("refused").to_string();
    match e["code"].as_str() {
        None if e.is_null() => {
            let stopped = &reply["result"]["stopped"];
            let some = stopped.as_array().is_some_and(|s| !s.is_empty());
            Ready::Yes(if some {
                json!({ "stopped": stopped })
            } else {
                Value::Null
            })
        }
        // A server that does not know this never made a bot of the newer kind.
        Some("unknown_method" | "invalid_request") => Ready::Yes(Value::Null),
        Some("not_ready") => Ready::Closed(why),
        _ => Ready::No(why),
    }
}

/// What is told when the build came though the bots were not open.
pub fn not_opened(why: &str) -> Value {
    json!({ "stopped": [], "error": why })
}

/// The same in words, for the command line.
pub fn words(bots: &Value) -> Option<String> {
    if let Some(why) = bots["error"].as_str() {
        return Some(format!(
            "the bots could not be made ready for this build ({why}): those it cannot read stand still until a newer one is back"
        ));
    }
    let names = bots["stopped"].as_array()?.iter();
    let names: Vec<&str> = names.filter_map(Value::as_str).collect();
    (!names.is_empty()).then(|| {
        format!(
            "bots that this build cannot read, and that stand still until a newer one is back: {}",
            names.join(", ")
        )
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn target(manifest: Value) -> Target {
        serde_json::from_value(manifest).unwrap()
    }

    #[test]
    fn versions_compare_the_semver_way() {
        assert!(is_older("0.19.0", "0.20.0-preview.1"));
        assert!(is_older("0.20.0-preview.2", "0.20.0-preview.10"));
        assert!(is_older("0.20.0-preview.10", "0.20.0"));
        assert!(is_older("v0.9.0", "0.10.0"));
        assert!(!is_older("0.20.0", "0.20.0"));
        assert!(!is_older("", "0.20.0"));
    }

    #[test]
    fn a_build_reads_what_its_manifest_says_whatever_its_version() {
        // Older code on Preview has a higher version, and an old manifest no contract.
        assert!(target(json!({ "version": "9.0.0-preview.2" })).reads_less());
        assert!(target(json!({ "version": "9.0.0", "bot_contract": 1 })).reads_less());
        assert!(!target(json!({ "version": "0.1.0", "bot_contract": NEWEST })).reads_less());
        assert!(target(json!({})).reads_less());
    }

    #[test]
    fn bots_that_are_not_open_do_not_stop_the_way_back() {
        let error = |code: &str| json!({ "error": { "code": code, "message": "migration.json is broken" } });
        assert_eq!(ready(None), Ready::Yes(Value::Null));
        assert_eq!(
            ready(Some(&error("unknown_method"))),
            Ready::Yes(Value::Null)
        );
        let why = "migration.json is broken".to_string();
        assert_eq!(ready(Some(&error("not_ready"))), Ready::Closed(why.clone()));
        assert_eq!(ready(Some(&error("internal"))), Ready::No(why.clone()));
        assert!(words(&not_opened(&why)).unwrap().contains(&why));
    }

    #[test]
    fn who_stands_still_is_told_by_name() {
        let reply =
            |stopped: Value| json!({ "result": { "went_back": ["A"], "stopped": stopped } });
        assert_eq!(ready(Some(&reply(json!([])))), Ready::Yes(Value::Null));
        let Ready::Yes(bots) = ready(Some(&reply(json!(["Atlas", "Borea"])))) else {
            panic!()
        };
        assert!(words(&bots).unwrap().ends_with(": Atlas, Borea"));
        assert_eq!(words(&Value::Null), None);
    }
}
