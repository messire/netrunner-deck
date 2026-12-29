//! `deck.harness.*`: the index of the harness: `find`, `get`, `use` (ADR 0018).
//! Off until `orchestra.json` says `"tasks": true`; the older methods of this
//! name are in `api::accounts`.
//! The methods are in `deck_work::api`, a sample of each reply in
//! `server/fixtures/orch`.

use std::path::Path;
use std::sync::OnceLock;

use deck_accounts::harness_index::{project, Find, Index, Item, List, Live, Whole, Works};
use deck_accounts::harness_sync::Repo;
use deck_agent::provider::KitFiles;
use deck_catalog::{resolve, Catalogue, Kind, Resolved};
use deck_work::kit::{self, Kit, Offer, Want};
use deck_work::task::{attempt_id, Task};
use serde_json::{json, Value};

use super::opt_in::{unknown, Refused};
use super::role::{catalogue, switched_on, task_of};

pub(crate) fn answer(method: &str, params: &Value) -> Result<Value, Refused> {
    if !switched_on() {
        return Err(unknown("deck.harness.", method));
    }
    let task = task_of(params).map(|t| (t.id, t.cwd));
    // Its own folder counts, not the one it happens to stand in.
    let cwd = task.as_ref().map(|t| t.1.as_str());
    let cwd = cwd.or_else(|| params["cwd"].as_str());
    let projects: Vec<Repo> = cwd
        .and_then(|d| project(Path::new(d)))
        .into_iter()
        .collect();
    let task = task.map(|t| t.0);
    let extra = roles(task.as_deref(), projects.first().map(|p| p.key.as_str()));
    let index = live().with(&projects, extra);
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
            let whole = whole.ok_or(("not_found", format!("{id}: not there, or not for you")))?;
            Ok(json!(whole))
        }
        _ => Err(unknown("deck.harness.", method)),
    }
}

pub(crate) fn live() -> &'static Live {
    static LIVE: OnceLock<Live> = OnceLock::new();
    LIVE.get_or_init(Live::here)
}

/// Nothing while there is a policy: `deck.policy.*` does not decide about
/// items yet, and a file that limits must not be passed over.
fn may(_: &Item) -> bool {
    !hidden()
}

pub(crate) fn hidden() -> bool {
    crate::config::config_dir().join("policy.json").exists()
}

/// The key of the project a folder is in.
pub(crate) fn key_of(cwd: &str) -> Option<String> {
    project(Path::new(cwd)).map(|p| p.key)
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
#[allow(dead_code)] // The start of an attempt calls it (#134); nothing does before that.
pub(crate) fn kit_for(
    task: &Task,
    n: u32,
    provider: &str,
    model: Option<&str>,
    role: Option<&Resolved>,
) -> Result<(Kit, KitFiles), String> {
    let projects: Vec<Repo> = project(Path::new(&task.cwd)).into_iter().collect();
    let index = live().with(&projects, Vec::new());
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
    let content = |item: &kit::Item| {
        use deck_accounts::harness_sync::Content;
        let (hash, content) = live().content(&projects, &item.id)?;
        let content = match content {
            Content::Files(files) => kit::Content::Files(files),
            Content::Json(server) => kit::Content::Server(server),
        };
        Some((hash, content))
    };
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
