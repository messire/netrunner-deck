//! What a bot's Claude Code is started with, by the code of the server itself,
//! for `tools/bot-context`. A line on stdin: `{data, bot, run, workspace,
//! package, harness?, connectors?, system, ice}`; a line back: the arguments
//! and what is added to the environment, or `error`. Then Claude Code's `init`
//! as a line: a line back with what `profile::verdict` says. At the end of
//! stdin the run is over and its files go. `bot_start sweep DATA`: what the
//! server does when it starts.

use std::io::BufRead;
use std::path::{Path, PathBuf};

use deck_accounts::harness_index::{project, Index, Live, Works};
use deck_accounts::harness_sync::{Content, Places};
use deck_constructs::profile::{self, Have, Start};
use deck_constructs::spec::Harness;
use deck_work::{kit, limited};
use serde_json::{json, Value};

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if let [what, data] = args.as_slice() {
        assert_eq!(what, "sweep");
        return limited::sweep(Path::new(data));
    }
    let mut lines = std::io::stdin().lock().lines().map_while(Result::ok);
    let ask: Value = serde_json::from_str(&lines.next().expect("a line")).expect("JSON");
    let text = |name: &str| ask[name].as_str().unwrap_or("").to_string();
    let harness: Option<Harness> = serde_json::from_value(ask["harness"].clone()).expect("harness");
    let connectors: Vec<String> =
        serde_json::from_value(ask["connectors"].clone()).unwrap_or_default();
    let workspace = PathBuf::from(text("workspace"));
    let own = harness.as_ref().map(|h| (h, make(h, &connectors, &ask)));
    let own = match own {
        Some((_, Err(why))) => return println!("{}", json!({ "error": why })),
        Some((h, Ok(made))) => Some((h, made)),
        None => None,
    };
    let (ice, system) = (text("ice"), text("system"));
    let start = Start {
        mode: "bypassPermissions",
        ice: &ice,
        system: Some(&system),
        connectors: &connectors,
        own: own.as_ref().map(|(h, made)| (*h, &made.placed)),
        ..Default::default()
    };
    let env = profile::env(own.as_ref().map(|(_, made)| &made.placed));
    let env: serde_json::Map<String, Value> = env
        .into_iter()
        .map(|(k, v)| (k.to_string(), v.into()))
        .collect();
    println!(
        "{}",
        json!({ "args": profile::args(&start), "env": env, "cwd": workspace })
    );
    let init = lines.next();
    if let (Some(init), Some((h, made))) = (init, &own) {
        let init: Value = serde_json::from_str(&init).expect("init");
        let (has, judged) = profile::verdict(h, &connectors, &made.given, &init);
        println!("{}", json!({ "has": has, "refused": judged.err() }));
    }
    lines.for_each(drop);
}

fn make(h: &Harness, connectors: &[String], ask: &Value) -> Result<limited::Limited, String> {
    let text = |name: &str| ask[name].as_str().unwrap_or("");
    let places = Places::from_env();
    let live = Live::new(places.clone());
    let workspace = Path::new(text("workspace"));
    let projects: Vec<_> = project(workspace).into_iter().collect();
    let look = |id: &str| {
        let whole = live.with(&projects, Vec::new()).get(id, &|_| true)?;
        Some(Have {
            id: whole.item.id,
            hash: whole.item.hash,
            needs: whole.item.needs,
            broken: match whole.works {
                Works::No { why } => Some(why),
                _ => None,
            },
        })
    };
    let content = |item: &kit::Item| {
        let (hash, content) = live.content(&projects, &item.id)?;
        let content = match content {
            Content::Files(files) => kit::Content::Files(files),
            Content::Json(server) => kit::Content::Server(server),
        };
        Some((hash, content))
    };
    let mut skills = live.names(&projects, "skill");
    skills.extend(live.names(&projects, "command"));
    let scopes: Vec<String> = projects.iter().map(|p| p.key.clone()).collect();
    let mut folders = vec![workspace.to_path_buf()];
    folders.extend(projects.iter().map(|p| p.root.clone()));
    let ice = std::fs::read(text("ice")).expect("ICE's settings");
    let of = limited::For {
        bot: text("bot"),
        run: text("run"),
        harness: h,
        connectors,
        package: Path::new(text("package")),
        workspace,
        folders: &folders,
        ice: &serde_json::from_slice(&ice).expect("ICE's settings"),
        system: text("system"),
    };
    let node = limited::Node {
        scopes: &scopes,
        look: &look,
        content: &content,
        skills,
        agents: live.names(&projects, "agent"),
        claude_home: &places.claude_home,
        global: &places.global_config,
    };
    limited::make(Path::new(text("data")), &of, &node)
}
