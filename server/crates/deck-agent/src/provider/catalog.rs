//! The providers this server knows and `<config>/providers.json`.
//!
//! A new model needs no build: it comes from the program, or from that file.
//! `program` in it is set only by the user's own method (`deck.providers.set`).

use std::collections::BTreeMap;
use std::fs::{self, File as Disk, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use super::{claude, codex, demo, gemini};
use super::{
    Abilities, Ability, Able, Adapter, Billing, Limit, Model, Probe, CLAUDE, CODEX, DEMO, GEMINI,
};

const FILE: &str = "providers.json";

/// Who speaks to that provider's program; `None`: nobody here.
pub fn adapter(provider: &str) -> Option<Box<dyn Adapter>> {
    Some(match provider {
        CLAUDE => Box::new(claude::Claude::default()),
        CODEX => Box::new(codex::Codex::default()),
        GEMINI => Box::new(gemini::Gemini::default()),
        DEMO => Box::new(demo::Demo::default()),
        _ => return None,
    })
}

/// What its program can do, before it was looked at.
pub fn can(provider: &str) -> Abilities {
    match provider {
        CLAUDE => claude::can(),
        CODEX => codex::can(),
        GEMINI => gemini::can(),
        DEMO => demo::can(),
        _ => Abilities::default(),
    }
}

/// `providers.json`. Absent: Claude alone, as ever.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct File {
    pub v: u32,
    pub providers: BTreeMap<String, Entry>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Entry {
    pub enabled: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub program: Option<PathBuf>,
    /// Beside those the program names itself.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub models: Vec<Model>,
    /// From one account of this provider to another without being asked.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub auto_switch: bool,
}

impl File {
    /// No file, or one that cannot be read: Claude alone.
    pub fn load(config: &Path) -> File {
        File::read(config).unwrap_or_default()
    }

    fn read(config: &Path) -> io::Result<File> {
        match fs::read_to_string(config.join(FILE)) {
            Ok(text) => Ok(serde_json::from_str(&text)?),
            Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(File::default()),
            Err(err) => Err(err),
        }
    }

    /// What the user sets. Several servers of one user share the file.
    pub fn set(config: &Path, set: &Set) -> Result<File, String> {
        let provider = set.provider.as_str();
        if ![CLAUDE, CODEX, GEMINI, DEMO].contains(&provider) {
            return Err(format!("no provider {provider} is known here"));
        }
        if provider == CLAUDE && set.enabled == Some(false) {
            return Err("Claude Code cannot be switched off".into());
        }
        if provider == CLAUDE && set.program.is_some() {
            return Err("Claude Code is the one this machine's PATH has".into());
        }
        let program = set.program.as_deref().map(str::trim);
        if let Some(path) = program.filter(|p| !p.is_empty()) {
            if !Path::new(path).is_absolute() || !Path::new(path).is_file() {
                return Err(format!("{path} is no program: give its whole path"));
            }
        }
        let disk = |err: io::Error| format!("{FILE}: {err}");
        fs::create_dir_all(config).map_err(disk)?;
        let lock = OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true)
            .open(config.join(".providers.lock"))
            .map_err(disk)?;
        lock.lock().map_err(disk)?;
        // (One that cannot be read is not written over.)
        let mut file = File::read(config).map_err(disk)?;
        file.v = 1;
        let entry = file.providers.entry(provider.into()).or_default();
        entry.enabled = set.enabled.unwrap_or(entry.enabled || provider == CLAUDE);
        entry.auto_switch = set.auto_switch.unwrap_or(entry.auto_switch);
        if let Some(program) = program {
            entry.program = Some(PathBuf::from(program)).filter(|_| !program.is_empty());
        }
        let new = config.join(format!(".{FILE}.new"));
        let text = serde_json::to_string_pretty(&file).map_err(|e| e.to_string())?;
        let write = || -> io::Result<()> {
            let mut out = Disk::create(&new)?;
            out.write_all(text.as_bytes())?;
            out.sync_all()?;
            fs::rename(&new, config.join(FILE))
        };
        write().map_err(disk)?;
        Ok(file)
    }

    /// The providers to show: the demo only if the file names it.
    pub fn known(&self) -> Vec<&'static str> {
        let demo = self.providers.contains_key(DEMO).then_some(DEMO);
        [CLAUDE, CODEX, GEMINI].into_iter().chain(demo).collect()
    }

    /// One of them, with what a look at its program said, if there was one.
    pub fn shown(&self, provider: &str, probe: Option<&Probe>) -> Shown {
        let entry = self.providers.get(provider);
        let looked = probe.cloned().unwrap_or_default();
        let mut models = looked.models;
        for m in entry.map(|e| e.models.as_slice()).unwrap_or_default() {
            // As the user has it.
            models.retain(|known| known.id != m.id);
            models.push(m.clone());
        }
        Shown {
            id: provider.into(),
            title: title(provider).into(),
            enabled: self.enabled(provider),
            installed: looked.installed,
            version: looked.version,
            min_version: None,
            support: looked.support,
            signed_in: looked.signed_in,
            billing: looked.billing,
            billing_why: looked.billing_why,
            limit: looked.limit,
            models,
            can: match probe {
                Some(_) => looked.can,
                None => can(provider),
            },
            at_ms: probe.map(|p| p.at_ms),
        }
    }

    /// Claude cannot be switched off here; every other is off until it is on.
    pub fn enabled(&self, provider: &str) -> bool {
        provider == CLAUDE || self.providers.get(provider).is_some_and(|e| e.enabled)
    }
}

fn unknown(limit: &Limit) -> bool {
    *limit == Limit::NotKnown
}

/// One provider of `deck.providers.list`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Shown {
    pub id: String,
    pub title: String,
    pub enabled: bool,
    pub installed: bool,
    pub version: Option<String>,
    pub min_version: Option<String>,
    pub support: Able,
    pub signed_in: Able,
    pub billing: Billing,
    pub billing_why: Option<String>,
    /// What its program says of itself; an account's own is with the accounts.
    #[serde(skip_serializing_if = "unknown")]
    pub limit: Limit,
    pub models: Vec<Model>,
    pub can: Abilities,
    /// When it was looked at; `None`: not yet.
    pub at_ms: Option<u64>,
}

impl Shown {
    /// Why no session can be begun on it (with `model`), in words for a
    /// person. `needs`: what the work asks of it; `alone`: nobody wrote it.
    pub fn refuses(&self, model: Option<&str>, needs: &[Ability], alone: bool) -> Option<String> {
        let title = &self.title;
        let not_known = |what: &str| Some(format!("{title}: it is not known {what}"));
        if !self.enabled {
            return Some(format!("{title} is switched off on this machine"));
        }
        if self.at_ms.is_none() {
            return not_known("yet whether it is installed: try again in a moment");
        }
        if !self.installed {
            return Some(format!("{title} is not installed on this machine"));
        }
        match &self.support {
            Able::Yes => {}
            Able::No { why } => return Some(format!("{title}: {why}")),
            Able::Unknown => return not_known("whether this version works here"),
        }
        match &self.signed_in {
            Able::Yes => {}
            Able::No { why } => return Some(format!("{title} is not signed in: {why}")),
            Able::Unknown => return not_known("whether it is signed in"),
        }
        if alone && !self.billing.automation() {
            let why = self
                .billing_why
                .as_deref()
                .unwrap_or("who pays is not known");
            return Some(format!("{title} starts nothing by itself: {why}"));
        }
        let lacks = |a: &Ability| self.can.need(title, *a).err();
        if let Some(no) = needs.iter().find_map(lacks) {
            return Some(no.message);
        }
        let model = model.filter(|m| !m.is_empty())?;
        let known = self.models.iter().find(|m| m.id == model);
        let Some(known) = known else {
            let all: Vec<&str> = self.models.iter().map(|m| m.id.as_str()).collect();
            return Some(format!(
                "{title} has no model {model} for this account; it has: {}",
                all.join(", ")
            ));
        };
        (needs.contains(&Ability::Images) && !known.images)
            .then(|| format!("{} of {title} reads no images", known.title))
    }
}

/// The reply of `deck.providers.list` and `.set`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct List {
    pub providers: Vec<Shown>,
}

/// The parameters of `deck.providers.set`: what is not named stays.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Set {
    pub provider: String,
    pub enabled: Option<bool>,
    /// Empty: none of the user's any more.
    pub program: Option<String>,
    pub auto_switch: Option<bool>,
}

/// The name a person knows it by.
pub fn title(provider: &str) -> &str {
    match provider {
        CLAUDE => "Claude Code",
        CODEX => "Codex",
        GEMINI => "Gemini",
        other => other,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn without_a_file_there_is_claude_alone() {
        let none = File::default();
        assert!(none.enabled(CLAUDE) && !none.enabled(CODEX) && !none.enabled(GEMINI));
        let off = r#"{"v":1,"providers":{"claude":{"enabled":false},"codex":{"enabled":true}}}"#;
        let file: File = serde_json::from_str(off).unwrap();
        assert!(file.enabled(CLAUDE) && file.enabled(CODEX));
    }

    #[test]
    fn a_third_provider_has_two_models_and_says_what_it_cannot() {
        let mut file = File::default();
        let look = |file: &File| {
            let env = crate::provider::ProbeEnv {
                program: "deck-demo".into(),
                home: None,
                now_ms: 5,
                run: &|_| Err("nothing is run".into()),
            };
            file.shown(DEMO, Some(&adapter(DEMO).unwrap().probe(&env)))
        };
        assert!(look(&file)
            .refuses(None, &[], false)
            .unwrap()
            .contains("switched off"));
        let more = r#"{"enabled":true,"models":[{"id":"demo-new","title":"New"}]}"#;
        let entry = serde_json::from_str(more).unwrap();
        file.providers.insert(DEMO.into(), entry);
        let shown = look(&file);
        for model in ["demo-large", "demo-small", "demo-new"] {
            assert_eq!(shown.refuses(Some(model), &[Ability::Resume], true), None);
        }
        let why = shown.refuses(Some("demo-huge"), &[], false).unwrap();
        assert!(why.contains("no model demo-huge") && why.contains("demo-small"));
        let why = shown.refuses(None, &[Ability::Rewind], false).unwrap();
        assert_eq!(
            why,
            "demo has no going back in a session: the demo keeps no history"
        );
        let why = file.shown(DEMO, None).refuses(None, &[], false).unwrap();
        assert!(why.contains("not known yet"));
        // Who pays is not known: a person may, nobody else.
        let mut shown = shown;
        shown.billing = Billing::Unknown;
        assert!(shown.refuses(None, &[], false).is_none());
        assert!(shown.refuses(None, &[], true).is_some());
        assert!(adapter("nobody").is_none());
    }

    #[test]
    fn the_users_file_keeps_what_is_not_named() {
        let dir = std::env::temp_dir().join(format!("deck-providers-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let old = r#"{"v":1,"providers":{"codex":{"enabled":false,"models":[{"id":"x"}]}}}"#;
        fs::write(dir.join(FILE), old).unwrap();
        let set = |provider: &str, enabled| Set {
            provider: provider.into(),
            enabled,
            ..Set::default()
        };
        let file = File::set(&dir, &set(CODEX, Some(true))).unwrap();
        assert!(file.enabled(CODEX) && file.providers[CODEX].models[0].id == "x");
        assert_eq!(File::load(&dir), file);
        assert!(File::set(&dir, &set(CLAUDE, Some(false))).is_err());
        assert!(File::set(&dir, &set("nobody", Some(true))).is_err());
        let program = Set {
            program: Some("relative".into()),
            ..set(CODEX, None)
        };
        assert!(File::set(&dir, &program).is_err());
        // One that cannot be read says nothing, and stays as it is.
        fs::write(dir.join(FILE), "{").unwrap();
        assert!(File::set(&dir, &set(CODEX, Some(true))).is_err());
        assert_eq!(File::load(&dir), File::default());
        assert_eq!(fs::read_to_string(dir.join(FILE)).unwrap(), "{");
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn the_sample_is_what_the_types_say() {
        let text = include_str!("../../../../fixtures/orch/deck.providers.list.json");
        let sample: serde_json::Value = serde_json::from_str(text).unwrap();
        let read: List = serde_json::from_value(sample["result"].clone()).unwrap();
        assert_eq!(serde_json::to_value(&read).unwrap(), sample["result"]);
    }
}
