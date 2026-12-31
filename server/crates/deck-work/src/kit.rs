//! What an attempt gets of the harness, in `<data>/kits/<attempt>/`. The
//! user's files and the environment of others are not touched.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use deck_catalog::Resolved;
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};

/// Kept with the attempt; its files are those of `deck_agent::provider::KitFiles`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Kit {
    /// `<task>/a<n>`
    pub attempt: String,
    /// Worked out for these: another model gets another kit.
    pub provider: String,
    pub model: Option<String>,
    pub items: Vec<Item>,
    /// What the role needs and is not to be had: named, never left out in silence.
    pub missing: Vec<Missing>,
    /// Of the items and their hashes.
    pub hash: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Item {
    /// The index's id.
    pub id: String,
    pub kind: String,
    pub hash: String,
    /// It stands in for this one.
    pub instead_of: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Missing {
    pub id: String,
    pub why: String,
}

/// The reply of `deck.task.kit`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Shown {
    pub kit: Option<Kit>,
}

/// So many items a kit has at most; what the role needs always comes first.
pub const ITEMS: usize = 8;

/// What the index has for this caller, as far as a kit asks about it.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Offer {
    pub id: String,
    pub kind: String,
    pub name: String,
    pub about: String,
    pub hash: String,
    /// The providers whose program takes it as it is.
    pub clients: Vec<String>,
    /// `mcp/<name>`: comes along.
    pub needs: Vec<String>,
    /// Why it does not work here; `None`: it does, or nobody tried.
    pub broken: Option<String>,
}

/// The offers for a kind (`None`: any) and some words, the nearest first.
pub type Offers<'a> = &'a dyn Fn(Option<&str>, &str) -> Vec<Offer>;

/// For whom a kit is chosen.
#[derive(Debug, Clone, Default)]
pub struct Want<'a> {
    pub attempt: String,
    pub provider: &'a str,
    pub model: Option<&'a str>,
    /// Of the resolved role: `skill/review`, `mcp/docs`.
    pub needs: &'a [String],
    /// What the task is about.
    pub words: &'a str,
}

/// `copilot-skill` is a skill too.
fn plain(kind: &str) -> &str {
    kind.rsplit('-').next().unwrap_or(kind)
}

/// Can this provider's program work with it? The text of a skill is for any
/// model, and an MCP server is the same program for all.
fn fits(offer: &Offer, provider: &str) -> bool {
    offer.clients.iter().any(|c| c == provider)
        || matches!(offer.kind.as_str(), "skill" | "agents-skill" | "mcp")
}

/// Why a kit cannot carry it: a server from another program's settings is in
/// that program's words, and without its keys.
fn foreign(offer: &Offer) -> Option<String> {
    let (client, _) = offer.kind.split_once('-')?;
    (plain(&offer.kind) == "mcp").then(|| format!("only the settings of {client} have it"))
}

/// Does it say of itself all that the name of the missing one says?
fn stands_in(offer: &Offer, name: &str) -> bool {
    let text = format!("{} {}", offer.name, offer.about).to_lowercase();
    let mut words = name
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty());
    words.all(|w| text.contains(&w.to_lowercase()))
}

/// The smallest set for this task, provider and model: what the role needs,
/// a stand-in for what is not to be had, and what is near to the task.
/// Another model gets another kit by the same way.
pub fn choose(want: &Want, offers: Offers) -> Kit {
    let mut kit = Kit {
        attempt: want.attempt.clone(),
        provider: want.provider.into(),
        model: want.model.map(str::to_string),
        ..Default::default()
    };
    let good = |o: &Offer| o.broken.is_none() && foreign(o).is_none() && fits(o, want.provider);
    for need in want.needs {
        let (kind, name) = need.split_once('/').unwrap_or(("skill", need));
        let all = offers(Some(kind), name);
        let all: Vec<&Offer> = all
            .iter()
            .filter(|o| plain(&o.kind) == plain(kind))
            .collect();
        let exact = || all.iter().filter(|o| o.name == name);
        if let Some(offer) = exact().find(|o| good(o)) {
            take(&mut kit, offer, None, offers);
        } else if let Some(offer) = all.iter().find(|o| good(o) && stands_in(o, name)) {
            take(&mut kit, offer, Some(need), offers);
        } else {
            let why = match exact().next() {
                Some(Offer {
                    broken: Some(why), ..
                }) => why.clone(),
                Some(o) => {
                    foreign(o).unwrap_or_else(|| format!("it does not work with {}", want.provider))
                }
                None => "there is none for this task".into(),
            };
            kit.missing.push(Missing {
                id: need.clone(),
                why,
            });
        }
    }
    for offer in offers(None, want.words) {
        if kit.items.len() >= ITEMS {
            break;
        }
        if good(&offer) && matches!(plain(&offer.kind), "skill" | "agent" | "command" | "mcp") {
            take(&mut kit, &offer, None, offers);
        }
    }
    kit.hash = deck_catalog::hash(&(&kit.provider, &kit.model, &kit.items, &kit.missing));
    kit
}

fn take(kit: &mut Kit, offer: &Offer, instead_of: Option<&String>, offers: Offers) {
    // In the kit a thing goes by its name: of two with one name, the first.
    let name = |id: &str| id.splitn(3, '/').nth(2).map(str::to_lowercase);
    let same = |i: &Item| plain(&i.kind) == plain(&offer.kind) && name(&i.id) == name(&offer.id);
    if kit.items.iter().any(same) {
        return;
    }
    kit.items.push(Item {
        id: offer.id.clone(),
        kind: offer.kind.clone(),
        hash: offer.hash.clone(),
        instead_of: instead_of.cloned(),
    });
    for name in offer.needs.iter().filter_map(|n| n.strip_prefix("mcp/")) {
        let servers = offers(Some("mcp"), name);
        let named = || {
            servers
                .iter()
                .filter(|o| o.name == name && plain(&o.kind) == "mcp")
        };
        if let Some(server) = named().find(|o| o.broken.is_none() && foreign(o).is_none()) {
            take(kit, server, None, offers);
            continue;
        }
        let why = named().find_map(|o| o.broken.clone().or_else(|| foreign(o)));
        let id = format!("mcp/{name}");
        if !kit.missing.iter().any(|m| m.id == id) {
            let why = why.unwrap_or_else(|| "there is none for this task".into());
            kit.missing.push(Missing { id, why });
        }
    }
}

/// What an item is made of, as it is on this node.
#[derive(Debug, Clone, PartialEq)]
pub enum Content {
    /// By their path in the item's folder.
    Files(BTreeMap<String, Vec<u8>>),
    /// An MCP server, with its keys.
    Server(Value),
}

/// Where the files of a kit are.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Written {
    pub plugin_dir: PathBuf,
    /// Also when there is no server in it: then there is none for this attempt.
    pub mcp_config: PathBuf,
    /// The kit in words, for a program that takes text.
    pub instructions: String,
}

/// `<data>/kits/<attempt>`
pub fn folder(data: &Path, attempt: &str) -> PathBuf {
    let name = crate::task::file_name(attempt);
    data.join("kits").join(name.trim_end_matches(".json"))
}

/// Writes the kit into its own folder, whole or not at all. `content` gives an
/// item with its hash of now, that of a server without its keys. An item that is
/// not there any more, or is another than was chosen, is an error: choose again.
pub fn write(
    data: &Path,
    kit: &Kit,
    role: Option<&Resolved>,
    content: &dyn Fn(&Item) -> Option<(String, Content)>,
) -> Result<Written, String> {
    let written = write_new(data, kit, role, content);
    if written.is_err() {
        // The keys of its servers may be in there already.
        let _ = gone(&half(&folder(data, &kit.attempt)));
    }
    written
}

/// Where a kit is made before it is whole.
fn half(dir: &Path) -> PathBuf {
    let mut name = dir.as_os_str().to_owned();
    name.push(".new");
    name.into()
}

fn write_new(
    data: &Path,
    kit: &Kit,
    role: Option<&Resolved>,
    content: &dyn Fn(&Item) -> Option<(String, Content)>,
) -> Result<Written, String> {
    let dir = folder(data, &kit.attempt);
    let new = half(&dir);
    let err = |e: std::io::Error| format!("the kit {}: {e}", kit.attempt);
    gone(&new).map_err(err)?;
    private_dir(&new).map_err(err)?;
    let mut servers = Map::new();
    let mut words = String::new();
    for item in &kit.items {
        let name = name_of(item)?;
        let (hash, what) =
            content(item).ok_or_else(|| format!("{} is not there any more", item.id))?;
        if hash != item.hash {
            return Err(format!("{} was changed since it was chosen", item.id));
        }
        match (plain(&item.kind), what) {
            ("mcp", Content::Server(server)) => {
                words += &format!("- MCP server {name}\n");
                servers.insert(name.into(), server);
            }
            (kind @ ("skill" | "agent" | "command"), Content::Files(files)) => {
                let base = match kind {
                    // A skill is a folder, the others are one file `<name>.md`.
                    "skill" => format!("plugin/skills/{name}"),
                    kind => match name.rsplit_once('/') {
                        Some((folder, _)) => format!("plugin/{kind}s/{folder}"),
                        None => format!("plugin/{kind}s"),
                    },
                };
                for (path, bytes) in &files {
                    let path = format!("{base}/{path}");
                    inside(&path)?;
                    file(&new.join(&path), bytes).map_err(err)?;
                }
                let main = if files.contains_key("SKILL.md") {
                    Some("SKILL.md")
                } else {
                    files.keys().next().map(String::as_str)
                };
                let main = dir.join(&base).join(main.unwrap_or_default());
                words += &format!(
                    "- {kind} {name}: read {} when you need it\n",
                    main.display()
                );
            }
            _ => return Err(format!("{}: not for a kit", item.id)),
        }
    }
    for m in &kit.missing {
        words += &format!("- not to be had: {} ({})\n", m.id, m.why);
    }
    let json = |v: &dyn Fn() -> serde_json::Result<Vec<u8>>| v().map_err(|e| e.to_string());
    let plugin =
        json!({ "name": "kit", "version": "1.0.0", "description": "What this task was given" });
    let servers = json!({ "mcpServers": servers });
    let mut all = vec![
        (
            "plugin/.claude-plugin/plugin.json",
            json(&|| serde_json::to_vec_pretty(&plugin))?,
        ),
        ("mcp.json", json(&|| serde_json::to_vec_pretty(&servers))?),
        ("kit.json", json(&|| serde_json::to_vec_pretty(kit))?),
    ];
    if let Some(role) = role {
        // The assignment keeps the role as it was: the catalogue goes on.
        all.push(("role.json", json(&|| serde_json::to_vec_pretty(role))?));
    }
    for (path, bytes) in all {
        file(&new.join(path), &bytes).map_err(err)?;
    }
    gone(&dir).map_err(err)?;
    std::fs::rename(&new, &dir).map_err(err)?;
    Ok(Written {
        plugin_dir: dir.join("plugin"),
        mcp_config: dir.join("mcp.json"),
        instructions: words,
    })
}

/// The kit and the role an attempt was given.
pub fn read(data: &Path, attempt: &str) -> (Option<Kit>, Option<Resolved>) {
    fn one<T: serde::de::DeserializeOwned>(path: PathBuf) -> Option<T> {
        serde_json::from_slice(&std::fs::read(path).ok()?).ok()
    }
    let dir = folder(data, attempt);
    (one(dir.join("kit.json")), one(dir.join("role.json")))
}

/// The attempt is over: what it was given stays known, the copies and the
/// keys of its servers go.
pub fn clear(data: &Path, attempt: &str) -> std::io::Result<()> {
    let dir = folder(data, attempt);
    gone(&half(&dir))?;
    gone(&dir.join("plugin"))?;
    match std::fs::remove_file(dir.join("mcp.json")) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e),
        _ => Ok(()),
    }
}

/// The name in an index id, `<scope>/<kind>/<name>`.
fn name_of(item: &Item) -> Result<&str, String> {
    let name = item.id.splitn(3, '/').nth(2);
    let name = name.ok_or_else(|| format!("{}: not an id of the index", item.id))?;
    inside(name).map(|()| name)
}

/// Names and paths come from files of others: none leads out of the kit.
fn inside(path: &str) -> Result<(), String> {
    let bad = |p: &str| p.is_empty() || p == "." || p == ".." || p.contains(['\\', ':', '\0']);
    match path.split('/').any(bad) {
        true => Err(format!("{path}: no path for a kit")),
        false => Ok(()),
    }
}

fn gone(dir: &Path) -> std::io::Result<()> {
    match std::fs::remove_dir_all(dir) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e),
        _ => Ok(()),
    }
}

/// For the user alone: an MCP server's keys are in there.
pub(crate) fn private_dir(dir: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(dir)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700))?;
    }
    Ok(())
}

pub(crate) fn file(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    std::fs::write(path, bytes)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        // The index knows contents, not modes; a script says what it is.
        let mode = if bytes.starts_with(b"#!") {
            0o700
        } else {
            0o600
        };
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode))?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn offer(kind: &str, name: &str, about: &str) -> Offer {
        Offer {
            id: format!("user/{kind}/{name}"),
            kind: kind.into(),
            name: name.into(),
            about: about.into(),
            hash: format!("h-{name}"),
            clients: vec!["claude".into()],
            ..Default::default()
        }
    }

    /// As the index gives them: by kind, those with one of the words.
    fn search(all: &[Offer], kind: Option<&str>, words: &str) -> Vec<Offer> {
        let has = |o: &&Offer| {
            let text = format!("{} {}", o.name, o.about).to_lowercase();
            let mut words = words.split([' ', '-']);
            words.any(|w| text.contains(&w.to_lowercase()))
        };
        let of = |o: &&Offer| kind.is_none_or(|k| k == plain(&o.kind));
        all.iter().filter(of).filter(has).cloned().collect()
    }

    fn want<'a>(provider: &'a str, needs: &'a [String]) -> Want<'a> {
        Want {
            attempt: "t/a1".into(),
            provider,
            model: Some("m"),
            needs,
            words: "queries",
        }
    }

    fn ids(kit: &Kit) -> Vec<&str> {
        kit.items.iter().map(|i| i.id.as_str()).collect()
    }

    #[test]
    fn what_is_missing_is_stood_in_for_or_named() {
        let broken = Offer {
            broken: Some("program/x is not to be had here".into()),
            ..offer("mcp", "docs", "")
        };
        let needy = Offer {
            needs: vec!["mcp/db".into()],
            ..offer("skill", "sql", "Mends queries")
        };
        let all = [
            broken,
            needy,
            offer("mcp", "db", ""),
            offer("skill", "code-review", "Reviews a change"),
            offer("agent", "planner", "Plans queries"),
        ];
        let needs = ["skill/review", "mcp/docs", "skill/draw"].map(String::from);
        let find = |kind: Option<&str>, words: &str| search(&all, kind, words);
        let kit = choose(&want("claude", &needs), &find);
        assert_eq!(
            ids(&kit),
            [
                "user/skill/code-review",
                "user/skill/sql",
                "user/mcp/db",
                "user/agent/planner"
            ]
        );
        assert_eq!(kit.items[0].instead_of.as_deref(), Some("skill/review"));
        let missing: Vec<_> = kit
            .missing
            .iter()
            .map(|m| (m.id.as_str(), m.why.as_str()))
            .collect();
        assert_eq!(missing[0], ("mcp/docs", "program/x is not to be had here"));
        assert_eq!(missing[1], ("skill/draw", "there is none for this task"));
        // Another provider: worked out again, and it is another kit.
        let needs = ["agent/planner".to_string()];
        let other = choose(&want("codex", &needs), &find);
        assert_eq!(ids(&other), ["user/skill/sql", "user/mcp/db"]);
        assert_eq!(other.missing[0].why, "it does not work with codex");
        assert_ne!(other.hash, kit.hash);
    }

    #[test]
    fn one_name_is_one_thing_and_a_foreign_server_is_named() {
        let mut theirs = offer("skill", "review", "Mends queries");
        theirs.id = "app-1/skill/Review".into();
        let needy = Offer {
            needs: vec!["mcp/db".into()],
            ..offer("skill", "sql", "Mends queries")
        };
        let own = Offer {
            clients: vec!["codex".into()],
            ..offer("codex-mcp", "db", "for queries")
        };
        let all = [
            offer("skill", "review", "Mends queries"),
            theirs,
            needy,
            own,
        ];
        let find = |kind: Option<&str>, words: &str| search(&all, kind, words);
        for provider in ["claude", "codex"] {
            let kit = choose(&want(provider, &["mcp/db".into()]), &find);
            assert_eq!(ids(&kit), ["user/skill/review", "user/skill/sql"]);
            let missing = [Missing {
                id: "mcp/db".into(),
                why: "only the settings of codex have it".into(),
            }];
            assert_eq!(kit.missing, missing);
        }
    }

    #[test]
    fn a_kit_stays_small() {
        let all: Vec<Offer> = (0..160)
            .map(|n| offer("skill", &format!("s{n}"), "Mends queries"))
            .collect();
        let find = |kind: Option<&str>, words: &str| search(&all, kind, words);
        assert_eq!(choose(&want("claude", &[]), &find).items.len(), ITEMS);
    }

    #[test]
    fn two_kits_are_apart_and_nothing_leads_out() {
        let data =
            std::env::temp_dir().join(format!("deck-kit-{}", deck_constructs::runs::random()));
        let item = |kind: &str, name: &str| Item {
            id: format!("user/{kind}/{name}"),
            kind: kind.into(),
            ..Default::default()
        };
        let kit = |attempt: &str, items: Vec<Item>| Kit {
            attempt: attempt.into(),
            items,
            ..Default::default()
        };
        let content = |i: &Item| {
            let what = match i.kind.as_str() {
                "mcp" => Content::Server(json!({"command": "x", "env": {"K": "key"}})),
                "skill" => Content::Files(BTreeMap::from([
                    ("SKILL.md".into(), b"body".to_vec()),
                    ("bin/run.sh".into(), b"#!/bin/sh\n".to_vec()),
                ])),
                _ => Content::Files(BTreeMap::from([("sync.md".into(), b"body".to_vec())])),
            };
            Some((String::new(), what))
        };
        let first = kit(
            "t/a1",
            vec![item("skill", "one"), item("command", "git/sync")],
        );
        let role = Resolved {
            id: "critic".into(),
            ..Default::default()
        };
        let a = write(&data, &first, Some(&role), &content).unwrap();
        let b = write(
            &data,
            &kit("t/a2", vec![item("mcp", "docs")]),
            None,
            &content,
        )
        .unwrap();
        assert_ne!(a.plugin_dir, b.plugin_dir);
        assert!(a.plugin_dir.join("skills/one/bin/run.sh").is_file());
        assert!(a.plugin_dir.join("commands/git/sync.md").is_file());
        assert!(!b.plugin_dir.join("skills").exists());
        let servers = |w: &Written| -> Value {
            serde_json::from_slice(&std::fs::read(&w.mcp_config).unwrap()).unwrap()
        };
        assert_eq!(servers(&a), json!({"mcpServers": {}}));
        assert_eq!(servers(&b)["mcpServers"]["docs"]["env"]["K"], "key");
        assert_eq!(read(&data, "t/a1"), (Some(first), Some(role)));
        clear(&data, "t/a2").unwrap();
        assert!(!b.mcp_config.exists() && read(&data, "t/a2").0.is_some());

        let out = kit("t/a3", vec![item("skill", "../../x")]);
        assert!(write(&data, &out, None, &content).is_err());
        let bad = |_: &Item| {
            let files = BTreeMap::from([("../../x".into(), Vec::new())]);
            Some((String::new(), Content::Files(files)))
        };
        let out = kit("t/a3", vec![item("skill", "x")]);
        assert!(write(&data, &out, None, &bad).is_err());
        assert!(write(&data, &out, None, &|_| None).is_err());
        assert!(!folder(&data, "t/a3").exists());

        // It fails after the server's key was written, or was killed there.
        let keyed = kit("t/a3", vec![item("mcp", "docs"), item("skill", "one")]);
        let half = half(&folder(&data, "t/a3"));
        std::fs::create_dir_all(folder(&data, "t/a3").parent().unwrap()).unwrap();
        std::fs::write(folder(&data, "t/a3"), "in the way").unwrap();
        assert!(write(&data, &keyed, None, &content).is_err() && !half.exists());
        std::fs::remove_file(folder(&data, "t/a3")).unwrap();
        std::fs::create_dir_all(&half).unwrap();
        std::fs::write(half.join("mcp.json"), "key").unwrap();
        clear(&data, "t/a3").unwrap();
        assert!(!half.exists());

        // Another content than the one that was chosen.
        let mut chosen = item("skill", "one");
        chosen.hash = "of then".into();
        let changed = write(&data, &kit("t/a3", vec![chosen]), None, &content);
        assert!(changed.unwrap_err().contains("changed"));
        std::fs::remove_dir_all(&data).unwrap();
    }
}
