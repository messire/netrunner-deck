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
use deck_work::apply::Fit;
use deck_work::kit::{self, Kit, Offer, Want};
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
