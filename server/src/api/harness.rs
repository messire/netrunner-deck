//! `deck.harness.*`: the index of the harness: `find`, `get`, `use` (ADR 0018).
//! Off until `orchestra.json` says `"tasks": true`; the older methods of this
//! name are in `api::accounts`.
//! The methods are in `deck_work::api`, a sample of each reply in
//! `server/fixtures/orch`.

use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use deck_accounts::harness_index::{project, Find, Index, Item, List, Live, Whole, Works};
use deck_accounts::harness_sync::{Places, Repo};
use deck_agent::provider::KitFiles;
use deck_catalog::{resolve, Catalogue, Kind, Resolved};
use deck_constructs::profile::{self, Have};
use deck_constructs::spec::{Harness, Spec};
use deck_work::apply::Fit;
use deck_work::kit::{self, Kit, Offer, Want};
use deck_work::limited::{self, Limited};
use deck_work::policy::{Policy, What, Who};
use deck_work::task::{attempt_id, Task};
use serde_json::{json, Value};

use super::opt_in::{unknown, Refused};
use super::policy::Now;
use super::role::{catalogue, switched_on, task_of};

pub(crate) fn answer(method: &str, params: &Value) -> Result<Value, Refused> {
    if !switched_on() {
        return Err(unknown("deck.harness.", method));
    }
    let task = task_of(params);
    // Its own folder counts, not the one it happens to stand in.
    let cwd = task.as_ref().map(|t| t.cwd.as_str());
    let cwd = cwd.or_else(|| params["cwd"].as_str());
    let projects: Vec<Repo> = cwd
        .and_then(|d| project(Path::new(d)))
        .into_iter()
        .collect();
    let id = task.as_ref().map(|t| t.id.as_str());
    let mut extra = roles(id, projects.first().map(|p| p.key.as_str()));
    let learned = deck_work::learn::offered(catalogue(), &super::role::by(params));
    extra.extend(learned.iter().map(|(item, body)| in_index(item, body)));
    let index = live().with(&projects, extra);
    let sees = sees(params, task.as_ref());
    let may = |i: &Item| i.scope == "user" || sees;
    match method {
        "find" => {
            let find: Find = serde_json::from_value(params.clone())
                .map_err(|e| ("invalid_params", e.to_string()))?;
            let items = index.find(&find, &may);
            Ok(json!(List { items }))
        }
        "get" | "use" => {
            let id = params["id"].as_str().unwrap_or("");
            let whole = index.get(id, &may);
            let mut whole =
                whole.ok_or(("not_found", format!("{id}: not there, or not for you")))?;
            let name = id.strip_prefix("user/learned/");
            let one = name.and_then(|name| learned.iter().find(|(item, _)| item.id == name));
            if let Some((item, body)) = one {
                let seen = params["seen"].as_str().unwrap_or("");
                let (fit, text) = super::learn::fits(body, task.as_ref(), seen);
                whole.text = text;
                if fit != Fit::Whole {
                    whole.works = Works::No {
                        why: "only similar to this case: its text says what is missing".into(),
                    };
                }
                let worked = params["worked"].as_bool();
                let taken = method == "use" && (fit == Fit::Whole || worked.is_some());
                if let Some(task) = task.as_ref().filter(|_| taken) {
                    super::learn::uses(task, &item.id, item.active, worked)?;
                }
            }
            Ok(json!(whole))
        }
        _ => Err(unknown("deck.harness.", method)),
    }
}

pub(crate) fn live() -> &'static Live {
    static LIVE: OnceLock<Live> = OnceLock::new();
    LIVE.get_or_init(Live::here)
}

/// May this caller see what is of its own project? What is of another is not
/// in the index at all, and the user's own things are for all sessions.
fn sees_own(who: &Who) -> bool {
    let project = who.cwd.clone().unwrap_or_default();
    Now.decide(who, &What::See { project }).allowed()
}

/// The same for whoever sends a request; the user sees all.
pub(crate) fn sees(params: &Value, task: Option<&Task>) -> bool {
    let agent = ["pane", "mark"].iter().any(|k| params[k].is_string());
    let cwd = task.map(|t| t.cwd.clone());
    let who = Who {
        cwd: cwd.or_else(|| params["cwd"].as_str().map(str::to_string)),
        ..who_of(task)
    };
    !agent || sees_own(&who)
}

fn who_of(task: Option<&Task>) -> Who {
    let Some(task) = task else {
        return Who::default();
    };
    let attempt = task.attempt.clone().unwrap_or_default();
    let some = |s: String| Some(s).filter(|s| !s.is_empty());
    Who {
        cwd: Some(task.cwd.clone()),
        class: task.class,
        task: Some(task.id.clone()),
        session: some(attempt.session),
        provider: some(attempt.provider),
        account: attempt.account,
        model: attempt.model,
        ..Default::default()
    }
}

/// The key of the project a folder is in.
pub(crate) fn key_of(cwd: &str) -> Option<String> {
    project(Path::new(cwd)).map(|p| p.key)
}

/// A learned item as the index names it; its text comes with how it fits.
fn in_index(item: &deck_catalog::Item, body: &deck_catalog::item::Learned) -> Whole {
    Whole {
        item: Item {
            id: format!("user/learned/{}", item.id),
            kind: "learned".into(),
            scope: body.scope.clone().unwrap_or_else(|| "user".into()),
            name: item.id.clone(),
            about: item.title.clone(),
            words: body.signs.clone(),
            hash: deck_catalog::hash(body),
            version: Some(item.active.to_string()),
            ..Default::default()
        },
        works: Works::Yes,
        ..Default::default()
    }
}

/// The roles this caller could be given now.
fn roles(task: Option<&str>, project: Option<&str>) -> Vec<Whole> {
    let all = catalogue();
    let items = all.list(Kind::Role).unwrap_or_default();
    let usable = items.into_iter().filter_map(|item| {
        let role = resolve::assign(all, &item.id, task, project).ok()?;
        Some(Whole {
            item: Item {
                id: format!("user/role/{}", item.id),
                kind: "role".into(),
                scope: role.role.scope.clone().unwrap_or_else(|| "user".into()),
                name: item.id,
                about: role.role.purpose.clone(),
                words: vec![item.title],
                hash: role.hash.clone(),
                version: Some(role.version.to_string()),
                ..Default::default()
            },
            works: Works::Yes,
            text: serde_json::to_string_pretty(&role).unwrap_or_default(),
            files: Vec::new(),
        })
    });
    usable.collect()
}

/// The kit of attempt `n` of `task`, chosen and written: before its program
/// starts, and again when provider or model change. `Task` and `KitFiles` are
/// for whoever starts it.
pub(crate) fn kit_for(
    task: &Task,
    n: u32,
    provider: &str,
    model: Option<&str>,
    role: Option<&Resolved>,
) -> Result<(Kit, KitFiles), String> {
    let projects: Vec<Repo> = project(Path::new(&task.cwd)).into_iter().collect();
    let index = live().with(&projects, Vec::new());
    let who = Who {
        provider: Some(provider.into()),
        model: model.map(str::to_string),
        ..who_of(Some(task))
    };
    let sees = sees_own(&who);
    let may = |i: &Item| i.scope == "user" || sees;
    let offers = |kind: Option<&str>, words: &str| {
        let find = Find {
            words: words.into(),
            kind: kind.map(str::to_string),
            limit: Some(50),
        };
        let found = index.find(&find, &may).into_iter();
        found.map(offer).collect::<Vec<_>>()
    };
    let words = format!("{} {}", task.title, task.goal);
    let want = Want {
        attempt: attempt_id(&task.id, n),
        provider,
        model,
        needs: role.map_or(&[], |r| &r.role.needs),
        words: &words,
    };
    let kit = kit::choose(&want, &offers);
    let content = |item: &kit::Item| content_of(&projects, item);
    let written = kit::write(&crate::session::data_dir(), &kit, role, &content)?;
    let files = KitFiles {
        plugin_dirs: vec![written.plugin_dir],
        mcp_config: Some(written.mcp_config),
        // All of Claude's: the plugin has its own copies of the chosen ones.
        skills_off: live().skills(&projects),
        instructions: Some(written.instructions).filter(|t| !t.is_empty()),
    };
    Ok((kit, files))
}

fn content_of(projects: &[Repo], item: &kit::Item) -> Option<(String, kit::Content)> {
    use deck_accounts::harness_sync::Content;
    let (hash, content) = live().content(projects, &item.id)?;
    let content = match content {
        Content::Files(files) => kit::Content::Files(files),
        Content::Json(server) => kit::Content::Server(server),
    };
    Some((hash, content))
}

/// Where a bot with a harness of its own works, as the index and the settings
/// see it.
struct Place {
    projects: Vec<Repo>,
    scopes: Vec<String>,
    places: Places,
    /// It may see what is of its project.
    sees: bool,
}

impl Place {
    fn of(workspace: &str) -> Place {
        let projects: Vec<Repo> = project(Path::new(workspace)).into_iter().collect();
        Place {
            scopes: projects.iter().map(|p| p.key.clone()).collect(),
            projects,
            places: Places::from_env(),
            sees: sees_own(&Who {
                cwd: Some(workspace.into()),
                ..Default::default()
            }),
        }
    }

    fn look(&self, id: &str) -> Option<Have> {
        let may = |i: &Item| i.scope == "user" || self.sees;
        let whole = live().with(&self.projects, Vec::new()).get(id, &may)?;
        Some(Have {
            id: whole.item.id,
            hash: whole.item.hash,
            needs: whole.item.needs,
            broken: match whole.works {
                Works::No { why } => Some(why),
                _ => None,
            },
        })
    }

    /// The folders whose settings count, the one it starts in first.
    fn folders(&self, all: &[&str]) -> Vec<PathBuf> {
        let named = all.iter().map(PathBuf::from);
        named
            .chain(self.projects.iter().map(|p| p.root.clone()))
            .collect()
    }

    fn theirs(&self, folders: &[&str]) -> Result<profile::Theirs, String> {
        let files = profile::settings_files(&self.places.claude_home, &self.folders(folders));
        profile::theirs(&files, Path::new(folders[0]))
    }
}

/// The data folder of the bots' own server: its lock says whose runs they are.
pub(crate) fn of_bots() -> PathBuf {
    crate::api::socket_path().with_file_name("")
}

/// The files of a run with a harness of its own; they go when it is dropped.
pub(crate) fn limited_for(
    whole: &deck_constructs::Whole,
    harness: &Harness,
    ice: &str,
    system: &str,
) -> Result<Limited, String> {
    // Where it goes on in another folder, its workspace is beside that.
    let workspace = whole.also.unwrap_or(whole.folder);
    let place = Place::of(workspace);
    let ice = std::fs::read_to_string(ice).map_err(|e| format!("ICE's settings: {e}"))?;
    let ice: Value = serde_json::from_str(&ice).map_err(|e| format!("ICE's settings: {e}"))?;
    let names = |kinds: &[&str]| -> Vec<String> {
        let all = kinds.iter();
        all.flat_map(|k| live().names(&place.projects, k)).collect()
    };
    let of = limited::For {
        bot: &whole.run.bot,
        run: &whole.run.run,
        harness,
        connectors: whole.connectors,
        package: whole.package,
        workspace: Path::new(workspace),
        folders: &place.folders(&[whole.folder, workspace]),
        ice: &ice,
        system,
    };
    let node = limited::Node {
        scopes: &place.scopes,
        look: &|id| place.look(id),
        content: &|item| content_of(&place.projects, item),
        skills: names(&["skill", "command"]),
        agents: names(&["agent"]),
        claude_home: &place.places.claude_home,
        global: &place.places.global_config,
    };
    limited::make(&of_bots(), &of, &node)
}

/// What the harness of its own in `spec` names and this node has not.
pub(crate) fn lacks(spec: &Spec) -> Vec<String> {
    let Some((a, folder)) = spec.whole() else {
        return Vec::new();
    };
    let Some(harness) = &a.harness else {
        return Vec::new();
    };
    let place = Place::of(folder);
    let look = |id: &str| place.look(id);
    let found = profile::resolve(harness, &a.connectors, &place.scopes, &look);
    let (found, mut out) = match found {
        Ok(found) => (found, Vec::new()),
        Err(lacks) => (Vec::new(), lacks),
    };
    match place.theirs(&[folder]) {
        Ok(theirs) => out.extend(theirs.forbids(&found, &a.connectors)),
        Err(why) => out.push(why),
    }
    out
}

/// Do the user's or the project's own hooks look at calls before they are
/// made? Settings that cannot be read may say so.
pub(crate) fn guards(spec: &Spec) -> bool {
    let theirs = spec.whole().map(|(_, dir)| Place::of(dir).theirs(&[dir]));
    theirs.is_some_and(|t| t.map_or(true, |t| t.guards()))
}

fn offer(found: deck_accounts::harness_index::Found) -> Offer {
    let item = found.item;
    Offer {
        id: item.id,
        kind: item.kind,
        name: item.name,
        about: item.about,
        hash: item.hash,
        clients: item.clients,
        needs: item.needs,
        broken: match found.works {
            Works::No { why } => Some(why),
            _ => None,
        },
    }
}
