//! One side of a comparison of a bot with a cheaper draft of itself (#229):
//! a real Claude Code that can only read, beside stand-ins for its servers
//! (`deck-server construct-stand-in`). What it may do and when it is refused
//! `deck_constructs::{compare, stand_in}` say; here it is started. Its files
//! are in a folder of its own and go with it.

use std::io::{BufRead, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;

use deck_constructs::compare::{Did, Side};
use deck_constructs::stand_in::{self, Answers, Profile, StandIn, SETTINGS};
use deck_constructs::{AskError, Asker, Whole};
use serde_json::{json, Map, Value};

use crate::api::ask::{self, Asked};

/// The word after `deck-server`; no person types it.
pub(crate) const STAND_IN: &str = "construct-stand-in";

fn failed(why: impl ToString) -> AskError {
    AskError::Failed(why.to_string())
}

/// The run's own folder, for nobody else to read; gone when it is dropped.
struct Folder(PathBuf);

impl Folder {
    fn new(whole: &Whole) -> std::io::Result<Folder> {
        // (What a crash leaves goes with the rest of it at the next start.)
        let tmp = crate::api::socket_path().with_file_name("construct-tmp");
        std::fs::create_dir_all(&tmp)?;
        let dir = Folder(tmp.join(format!("compare-{}-{}", whole.run.bot, whole.run.run)));
        #[allow(unused_mut)]
        let mut make = std::fs::DirBuilder::new();
        #[cfg(unix)]
        std::os::unix::fs::DirBuilderExt::mode(&mut make, 0o700);
        make.create(&dir.0)?;
        Ok(dir)
    }

    fn file(&self, name: &str, text: &str) -> std::io::Result<String> {
        let path = self.0.join(name);
        std::fs::write(&path, text)?;
        Ok(path.to_string_lossy().into_owned())
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Can it be compared as far as the files of the node tell? What a Skill, an
/// agent or a command brings of its own would run on one side at least.
pub(crate) fn looks(side: &Side) -> Result<Did, AskError> {
    let whole = &side.whole;
    if ask::claude().is_none() {
        return Err(failed("Claude Code is not on this node"));
    }
    for folder in [Some(whole.folder), whole.also].into_iter().flatten() {
        ask::may_have(folder, whole.model)?;
    }
    let user = deck_accounts::home_dir().map(|h| h.join(".claude"));
    let own = [Some(whole.folder), whole.also].into_iter().flatten();
    let own = own.map(|f| Path::new(f).join(".claude"));
    let roots: Vec<PathBuf> = user.into_iter().chain(own).collect();
    for name in side.names {
        let texts = stand_in::texts_of(name, &roots).map_err(failed)?;
        for text in texts {
            if let Some(what) = stand_in::brings(&text) {
                return Err(failed(format!(
                    "{name} brings {what} of its own, and those do not run in a comparison"
                )));
            }
        }
    }
    Ok(Did::default())
}

/// A harness of its own as this run gets it; its files go with `made`.
struct Own {
    profile: Profile,
    settings: String,
    env: Vec<(&'static str, String)>,
    made: deck_work::limited::Limited,
}

impl Own {
    /// The servers its run would have: named, or needed by what is named.
    fn servers<'a>(&'a self, whole: &'a Whole) -> Vec<&'a str> {
        let named = self.made.given.items.keys();
        let named = named.filter_map(|i| i.strip_prefix("mcp/"));
        let connectors = whole.connectors.iter().map(String::as_str);
        named.chain(connectors).collect()
    }
}

/// The same files as for a run (#226), so that both cost what they will cost.
fn limited(whole: &Whole, system: &str) -> Result<Option<Own>, AskError> {
    let Some(harness) = whole.harness else {
        return Ok(None);
    };
    let ice = crate::ice_settings_file().map_err(failed)?;
    let made = crate::api::harness::limited_for(whole, harness, &ice, system).map_err(failed)?;
    let settings = std::fs::read_to_string(&made.placed.settings).map_err(failed)?;
    let settings = serde_json::from_str(&settings).map_err(failed)?;
    let path = |p: &Path| p.to_string_lossy().into_owned();
    Ok(Some(Own {
        profile: Profile {
            // (Left out, they are all: then those that read.)
            tools: harness
                .tools
                .clone()
                .unwrap_or_else(|| stand_in::READS.map(String::from).into()),
            plugin_dir: Some(path(&made.placed.plugin)),
            system_file: Some(path(&made.placed.system)),
        },
        settings: stand_in::settings(settings).to_string(),
        env: deck_constructs::profile::env(Some(&made.placed)),
        made,
    }))
}

/// One session of one side, from its start to its last words.
pub(crate) fn claude_tries(side: &Side, stop: &AtomicBool) -> Result<Did, AskError> {
    looks(side)?;
    let whole = &side.whole;
    let program = ask::claude().ok_or_else(|| failed("Claude Code is not on this node"))?;
    let system = match &whole.told {
        Some(more) => format!("{}\n\n{more}", ask::WHOLE_SYSTEM),
        None => ask::WHOLE_SYSTEM.into(),
    };
    let dir = Folder::new(whole).map_err(failed)?;
    let own = limited(whole, &system)?;
    // With all the user has it has all servers too.
    let had = match &own {
        Some(own) => stand_in::answers_of(side.answers, &own.servers(whole)),
        None => side.answers.clone(),
    };
    let answers = dir
        .file("answers.json", &json!(had).to_string())
        .map_err(failed)?;
    let deck = std::env::current_exe().map_err(failed)?;
    let config = stand_in::mcp_config(&had, &deck.to_string_lossy(), &[STAND_IN, &answers]);
    let config = dir.file("mcp.json", &config.to_string()).map_err(failed)?;
    let settings = match &own {
        Some(own) => dir.file("settings.json", &own.settings).map_err(failed)?,
        None => SETTINGS.into(),
    };
    let mut command = crate::noninteractive_process::command(program);
    command
        .args(stand_in::argv(
            own.as_ref().map(|o| &o.profile),
            &had,
            &config,
            &settings,
            whole.model,
            &system,
        ))
        .current_dir(whole.folder)
        .env_remove(crate::api::SOCKET_PATH_ENV_VAR)
        .env_remove(crate::integration::HERDR_PANE_ID_ENV_VAR);
    if let Some(own) = &own {
        command.envs(own.env.iter().cloned());
    }
    let asker = Asker {
        run: &whole.run,
        checks: false,
    };
    let asked = Asked {
        mark: &whole.mark,
        prompt: whole.prompt,
        within: whole.within,
        who: ask::of_asker(&asker),
    };
    let mut calls = Vec::new();
    let r = ask::run(command, asked, stop, whole.on, &mut |v| {
        if v["type"] == "system" && v["subtype"] == "init" {
            stand_in::fits(v, &had, whole.command).map_err(AskError::Failed)?;
        }
        ask::note_calls(v, &mut calls);
        Ok(None)
    })?;
    if deck_agent::meter::api_failure(&r) {
        return Err(AskError::Later {
            reason: "Claude cannot be reached".into(),
            until_ms: None,
        });
    }
    Ok(Did {
        text: ask::text_of(&r)?,
        cost: ask::cost_of(&r),
        calls: calls.into_iter().map(|(_, c)| c).collect(),
    })
}

/// `deck-server construct-stand-in FILE NAME`: the MCP server NAME, answering
/// from FILE. It knows nothing else and reaches nothing.
pub(crate) fn stands_in(args: &[String]) -> i32 {
    let [file, name] = args else { return 2 };
    let all = std::fs::read(file).ok();
    let all: Option<Answers> = all.and_then(|t| serde_json::from_slice(&t).ok());
    let answers: Option<Map<String, Value>> = all.and_then(|mut a| a.remove(name));
    let Some(answers) = answers else {
        eprintln!("no answers of {name}");
        return 1;
    };
    let mut server = StandIn::new(name, answers);
    let mut out = std::io::stdout();
    for line in std::io::stdin().lock().lines().map_while(Result::ok) {
        if let Some(reply) = server.reply(&line) {
            if writeln!(out, "{reply}").and_then(|()| out.flush()).is_err() {
                break;
            }
        }
    }
    0
}
