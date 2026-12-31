//! The files of one run of a bot with a harness of its own (#226): its kit,
//! its one settings file and a folder for what it puts aside. All of it is
//! the run's alone and goes with it; what a crash left goes when the server
//! starts. What belongs in there `deck_constructs::profile` says.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use deck_constructs::profile::{self, Given, Have, Placed};
use deck_constructs::spec::Harness;
use serde_json::Value;

use crate::kit::{self, Content, Kit};

/// Of a bot's run, among the kits of the tasks' attempts.
const OF_BOTS: &str = "construct-bot-";
/// Beside the kits, not in them: ICE lets nobody write there.
const TMP: &str = "construct-tmp";

/// The node's harness as the run may see it.
pub struct Node<'a> {
    /// The keys of the workspace's project.
    pub scopes: &'a [String],
    pub look: &'a dyn Fn(&str) -> Option<Have>,
    pub content: &'a dyn Fn(&kit::Item) -> Option<(String, Content)>,
    /// All names of the user's and the project's own Skills (and commands),
    /// and agents.
    pub skills: Vec<String>,
    pub agents: Vec<String>,
    /// `~/.claude`, and Claude Code's own file (`~/.claude.json`).
    pub claude_home: &'a Path,
    pub global: &'a Path,
}

/// Which run it is for.
pub struct For<'a> {
    pub bot: &'a str,
    pub run: &'a str,
    pub harness: &'a Harness,
    pub connectors: &'a [String],
    /// The bot's own files.
    pub package: &'a Path,
    pub workspace: &'a Path,
    /// All folders whose settings count: where it starts, its workspace, the
    /// project's root. The first is where it starts.
    pub folders: &'a [PathBuf],
    /// The settings with ICE's hook.
    pub ice: &'a Value,
    /// What the server adds to the system prompt.
    pub system: &'a str,
}

/// Goes when it is dropped.
#[derive(Debug)]
pub struct Limited {
    pub placed: Placed,
    pub given: Given,
    dirs: [PathBuf; 2],
}

impl Drop for Limited {
    fn drop(&mut self) {
        for dir in &self.dirs {
            let _ = std::fs::remove_dir_all(dir);
        }
    }
}

/// Makes the files of a run, or says what is missing for it: then there is
/// nothing of them.
pub fn make(data: &Path, of: &For, node: &Node) -> Result<Limited, String> {
    // The settings first: one that cannot be read stops everything.
    let folder = of.folders.first().ok_or("no folder to start in")?;
    let files = profile::settings_files(node.claude_home, of.folders);
    let mut theirs = profile::theirs(&files, folder)?;
    let found = profile::resolve(of.harness, of.connectors, node.scopes, node.look);
    let found = found.map_err(|lacks| lacks.join("; "))?;
    let off = theirs.forbids(&found, of.connectors);
    if !off.is_empty() {
        return Err(off.join("; "));
    }
    let (text, texts) = profile::instructions(of.harness, of.package, of.workspace)?;
    let servers = if profile::asks_account(of.connectors) {
        let global = std::fs::read(node.global).unwrap_or_default();
        let global = serde_json::from_slice(&global).unwrap_or_default();
        let others = profile::others_of_account(&global, of.connectors);
        theirs.deny.extend(others);
        None
    } else {
        let mcp = found
            .iter()
            .filter_map(|h| h.id.splitn(3, '/').nth(2).filter(|_| kind(&h.id) == "mcp"));
        Some(mcp.map(str::to_string).collect::<Vec<_>>())
    };
    let items: Vec<kit::Item> = (found.iter())
        .map(|h| kit::Item {
            id: h.id.clone(),
            kind: kind(&h.id).into(),
            hash: h.hash.clone(),
            instead_of: None,
        })
        .collect();
    let kit = Kit {
        attempt: format!("construct-{}-{}", of.bot, of.run),
        provider: "claude".into(),
        hash: deck_catalog::hash(&items),
        items,
        ..Default::default()
    };
    let dir = kit::folder(data, &kit.attempt);
    let name = dir.file_name().unwrap_or_default().to_string_lossy();
    let name = name.strip_prefix("construct-").unwrap_or(&name);
    let tmp = data.join(TMP).join(name);
    let mut out = Limited {
        placed: Placed {
            settings: dir.join("settings.json"),
            system: dir.join("system.md"),
            tmp: tmp.clone(),
            ..Default::default()
        },
        given: Given {
            items: BTreeMap::new(),
            texts,
            skills: node.skills.clone(),
            agents: node.agents.clone(),
            ..Default::default()
        },
        // From here on they go, whatever happens.
        dirs: [dir, tmp.clone()],
    };
    let written = kit::write(data, &kit, None, node.content)?;
    (out.placed.plugin, out.placed.mcp) = (written.plugin_dir, written.mcp_config);
    let named = |h: &Have| h.id.split_once('/').map(|(_, n)| n.to_string());
    let items = found
        .iter()
        .filter_map(|h| Some((named(h)?, h.hash.clone())));
    out.given.items = items.collect();
    let err = |e: std::io::Error| format!("the files of the run: {e}");
    let settings = profile::settings(of.ice, servers.as_deref(), &theirs.deny);
    out.given.theirs = theirs;
    kit::file(&out.placed.settings, settings.to_string().as_bytes()).map_err(err)?;
    let system = format!("{}{text}", of.system);
    kit::file(&out.placed.system, system.as_bytes()).map_err(err)?;
    kit::private_dir(&tmp).map_err(err)?;
    Ok(out)
}

fn kind(id: &str) -> &str {
    id.split('/').nth(1).unwrap_or("")
}

/// What a server that went down left behind. Only when no run of this folder's
/// bots is alive: after `Engine::open`, before their first one.
pub fn sweep(data: &Path) {
    let all = |dir: &str| std::fs::read_dir(data.join(dir)).into_iter().flatten();
    let of_bots = |e: &std::fs::DirEntry| e.file_name().to_string_lossy().starts_with(OF_BOTS);
    let kits = all("kits").flatten().filter(of_bots);
    for left in kits.chain(all(TMP).flatten()) {
        let _ = std::fs::remove_dir_all(left.path());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    struct Dir(PathBuf);
    impl Drop for Dir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn a_run_has_its_own_files_and_leaves_none() {
        let name = format!("deck-limited-{}", deck_constructs::runs::random());
        let d = Dir(std::env::temp_dir().join(name));
        let at = |p: &str| d.0.join(p);
        for (path, text) in [
            (
                "home/settings.json",
                r#"{"permissions":{"deny":["Bash(rm:*)"]}}"#,
            ),
            ("app/CLAUDE.md", "The rules."),
            ("data/kits/task_a1/kit.json", "{}"),
        ] {
            std::fs::create_dir_all(at(path).parent().unwrap()).unwrap();
            std::fs::write(at(path), text).unwrap();
        }
        let harness = |v: Value| -> Harness { serde_json::from_value(v).unwrap() };
        let look = |id: &str| {
            (id != "user/skill/gone").then(|| Have {
                id: id.into(),
                hash: "h".into(),
                ..Default::default()
            })
        };
        let content = |i: &kit::Item| {
            let what = match i.kind.as_str() {
                "mcp" => Content::Server(json!({ "command": "docs", "env": { "K": "key" } })),
                _ => Content::Files([("SKILL.md".to_string(), b"body".to_vec())].into()),
            };
            Some(("h".to_string(), what))
        };
        let node = Node {
            scopes: &[],
            look: &look,
            content: &content,
            skills: vec!["mine".into()],
            agents: Vec::new(),
            claude_home: &at("home"),
            global: &at("home/none.json"),
        };
        let folders = [at("app")];
        let run = |run: &str, h: Value| {
            let of = For {
                bot: "bot-1a",
                run,
                harness: &harness(h),
                connectors: &[],
                package: &at("bot"),
                workspace: &at("app"),
                folders: &folders,
                ice: &json!({ "hooks": { "PreToolUse": [1] } }),
                system: "SYS",
            };
            make(&at("data"), &of, &node)
        };
        let one = run(
            "7.1",
            json!({ "needs": ["skill/review", "mcp/docs"], "instructions": ["CLAUDE.md"] }),
        )
        .unwrap();
        let two = run("7.2", json!({ "tools": [] })).unwrap();
        let read = |p: &Path| std::fs::read_to_string(p).unwrap();
        assert_eq!(read(&one.placed.system), "SYS\n\n# CLAUDE.md\n\nThe rules.");
        assert_eq!(read(&two.placed.system), "SYS");
        let settings: Value = serde_json::from_str(&read(&one.placed.settings)).unwrap();
        assert_eq!(settings["hooks"]["PreToolUse"], json!([1]));
        assert_eq!(settings["permissions"]["deny"], json!(["Bash(rm:*)"]));
        assert_eq!(
            settings["allowedMcpServers"],
            json!([{ "serverName": "docs" }])
        );
        assert!(one.placed.plugin.join("skills/review/SKILL.md").is_file());
        assert!(!two.placed.plugin.join("skills").exists());
        assert!(!read(&two.placed.mcp).contains("docs"));
        assert_eq!(
            one.given.items.keys().collect::<Vec<_>>(),
            ["mcp/docs", "skill/review"]
        );
        assert_eq!(one.placed.tmp, at("data/construct-tmp/bot-1a-7_1"));
        assert_ne!(one.placed.tmp, two.placed.tmp);
        #[cfg(unix)]
        for private in [one.placed.plugin.parent().unwrap(), &one.placed.tmp] {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(
                private.metadata().unwrap().permissions().mode() & 0o777,
                0o700
            );
        }

        let left = || {
            let all = ["data/kits", "data/construct-tmp"].map(|p| std::fs::read_dir(at(p)));
            all.into_iter().flatten().flatten().flatten().count()
        };
        assert_eq!(left(), 5);
        drop(one);
        assert_eq!(left(), 3);
        // Refused: nothing of it, and why.
        let why = run("7.3", json!({ "needs": ["skill/gone"] })).unwrap_err();
        assert!(why.contains("skill/gone"), "{why}");
        assert_eq!(left(), 3);
        // The server went down in the middle: the next one clears up, a task's kit stays.
        std::mem::forget(two);
        sweep(&at("data"));
        assert_eq!(left(), 1);
        assert!(at("data/kits/task_a1/kit.json").is_file());
    }
}
