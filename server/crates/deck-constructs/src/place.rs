//! Where a new bot goes, and which bots here already do what it would
//! (ADR 0016, "Making one"). Both only say; an agent or the user decides.
//! No bot that exists is moved by any of this.

use serde_json::{json, Value};

use crate::spec::{Spec, Trigger, FEATURES};

/// Why `node` (as `deck.construct.node` tells it) cannot take this bot, as far
/// as it says; the rest is found by `check` on that node.
fn why_not(node: &Value, spec: &Spec) -> Vec<String> {
    let mut out = Vec::new();
    let named = |list: &str, what: &str| {
        let all = node[list].as_array();
        all.is_some_and(|l| l.iter().any(|x| x == what))
    };
    let speaks = node["contracts"].as_array().map_or_else(
        || node["contract"].as_u64() == Some(u64::from(spec.contract)),
        |l| {
            l.iter()
                .any(|c| c.as_u64() == Some(u64::from(spec.contract)))
        },
    );
    if !speaks {
        out.push(format!(
            "its deck-server does not know contract {}",
            spec.contract
        ));
    }
    for (needs, feature) in [
        (spec.life.is_some(), "life"),
        (spec.queue.is_some(), "queue"),
    ] {
        if needs && FEATURES.contains(&feature) && !named("features", feature) {
            out.push(format!("its deck-server does not do `{feature}` yet"));
        }
    }
    if spec.runs_programs() && node["programs_allowed"] != true {
        let why = node["reason"]
            .as_str()
            .unwrap_or("it does not hold programs");
        out.push(why.into());
    }
    // Only those every node looks for; another one `check` finds or not.
    const KNOWN: [&str; 12] = [
        "python3", "node", "bash", "sh", "git", "gh", "curl", "jq", "deno", "bun", "ruby", "perl",
    ];
    for (_, argv) in spec.work.programs() {
        if KNOWN.contains(&argv[0].as_str()) && !named("programs", &argv[0]) {
            out.push(format!("{} is not there", argv[0]));
        }
    }
    if spec.work.agent.is_some() && node["agent"] == false {
        out.push(
            node["agent_reason"]
                .as_str()
                .unwrap_or("no Claude there")
                .into(),
        );
    }
    out.dedup();
    out
}

/// The nodes in the order they come into question for a new bot, each with
/// `fits`, and the one to take: the user's order first, then the least load.
/// What the user said of the data of a node stands with it (`data`): whether
/// this bot's data may go there, a program cannot tell.
pub fn choose(nodes: &Value, prefer: &[String], spec: Option<&Spec>) -> Value {
    let same = |a: &str, b: &str| a.trim().to_lowercase() == b.trim().to_lowercase();
    let mut all: Vec<(Value, usize, bool, f64)> = Vec::new();
    for n in nodes.as_array().into_iter().flatten() {
        let mut n = n.clone();
        let name = n["name"].as_str().unwrap_or("").to_string();
        let id = n["id"].as_str().unwrap_or("").to_string();
        let mut why = Vec::new();
        if n["online"] != true || !n["node"].is_object() {
            why.push(
                n["reason"]
                    .as_str()
                    .unwrap_or("it does not answer")
                    .to_string(),
            );
        } else if let Some(spec) = spec {
            why = why_not(&n["node"], spec);
        }
        let place = (prefer.iter())
            .position(|p| same(p, &name) || same(p, &id))
            .unwrap_or(usize::MAX);
        n["fits"] = json!(why.is_empty());
        if !why.is_empty() {
            n["why_not"] = json!(why);
        }
        if place != usize::MAX {
            n["preferred"] = json!(place + 1);
        }
        let load = &n["node"]["load"];
        let (over, cpu) = (!load["over"].is_null(), load["cpu"].as_f64().unwrap_or(1.0));
        all.push((n, place, over, cpu));
    }
    all.sort_by(|a, b| {
        (a.0["fits"] != true, a.1, a.2)
            .cmp(&(b.0["fits"] != true, b.1, b.2))
            .then(a.3.total_cmp(&b.3))
            .then((a.0["here"] != true).cmp(&(b.0["here"] != true)))
    });
    let fits = all.iter().filter(|n| n.0["fits"] == true).count();
    let choice = all.first().filter(|_| fits > 0).map(|(n, place, ..)| {
        let why = match (fits, *place != usize::MAX) {
            (1, _) => "the only one that fits",
            (_, true) => "the first of the user's order that fits",
            _ => "the least load of those that fit; the user set no order",
        };
        json!({ "node": n["name"], "here": n["here"] == true, "why": why, "data": n["node"]["data"] })
    });
    let nodes: Vec<Value> = all.into_iter().map(|n| n.0).collect();
    json!({ "nodes": nodes, "choice": choice })
}

fn plain(text: &str) -> String {
    text.trim().to_lowercase()
}

/// How `had` is like the new `spec`, in words; empty: it is not.
pub fn like(had: &Spec, spec: &Spec) -> Vec<String> {
    let mut out = Vec::new();
    if says_something(spec) && had.identity() == spec.identity() {
        out.push("does the same".into());
    }
    let thing = |s: &Spec| {
        let life = s.life();
        Some((plain(life.source.as_deref()?), plain(life.id.as_deref()?)))
    };
    if let (Some(a), Some(b)) = (thing(had), thing(spec)) {
        if a == b {
            out.push(format!("follows {} of {} too", b.1, b.0));
        }
    }
    for a in &spec.permissions.actions {
        let same = |b: &crate::spec::Action| {
            plain(&b.kind) == plain(&a.kind) && plain(&b.target) == plain(&a.target)
        };
        if had.permissions.actions.iter().any(same) {
            out.push(format!("does {} in {} too", a.kind, a.target));
        }
    }
    for e in &spec.effects {
        if had.effects.iter().any(|h| plain(h) == plain(e)) {
            out.push(format!("has the same effect: {e}"));
        }
    }
    // One that only looks has no action to go by; what it looks at is here.
    let reads = |s: &Spec| !matches!(&s.config, Value::Null) && s.config != json!({});
    if reads(spec) && had.config == spec.config {
        out.push("works with the same config".into());
    }
    if plain(&had.name) == plain(&spec.name) {
        out.push("has the same name".into());
    }
    out
}

/// Is there anything in its identity? Two bots of which nothing is said are
/// not the same.
fn says_something(s: &Spec) -> bool {
    s.work.agent.is_some()
        || s.life().id.is_some()
        || !s.permissions.actions.is_empty()
        || !s.effects.is_empty()
        || !(s.config.is_null() || s.config == json!({}))
}

/// The key of the wish when the caller names none: said again, also in another
/// chat, it is the same bot.
pub fn request_key(spec: &Spec) -> String {
    format!("{}#{}", plain(&spec.name), spec.identity())
}

/// What the session of a whole Claude Code has to know of its bot beside the
/// prompt: by this it checks its work, and a critic does.
pub fn purpose(spec: &Spec) -> Option<String> {
    let mut out = Vec::new();
    if let Some(goal) = &spec.goal {
        out.push(format!("What this bot is for: {}", goal.trim()));
    }
    if !spec.accept.is_empty() {
        out.push(format!(
            "Its work is accepted when:\n- {}",
            spec.accept.join("\n- ")
        ));
    }
    if !spec.effects.is_empty() {
        out.push(format!(
            "All it may do outside, as its user knows it:\n- {}\nAnything else is for the user to decide.",
            spec.effects.join("\n- ")
        ));
    }
    (!out.is_empty()).then(|| out.join("\n"))
}

/// What a bot must say of its life before it is made; `None`: it does. The
/// choice stands in the refusal: whoever left it out has to make it now.
pub fn no_life(spec: &Spec) -> Option<&'static str> {
    (spec.contract >= 2 && spec.life.is_none()).then_some(
        "life is missing: say how long it lives. One look now needs no bot: do it, or hand it to a worker. \
`once`: until one round did its work. `until`: until its source says that something happened (merged, deployed). \
`deadline`: for a time. `persistent`: a standing duty, until the user ends it. See `deck-server construct help`",
    )
}

/// What it leaves open that its user or the next agent will ask: no reason to
/// refuse it.
pub fn unsaid(spec: &Spec) -> Vec<&'static str> {
    if spec.contract < 2 {
        return Vec::new();
    }
    let mut out = Vec::new();
    if spec.goal.is_none() {
        out.push("goal: what is true when it did its work");
    }
    if spec.accept.is_empty() {
        out.push("accept: how one sees that");
    }
    if spec.whole().is_some() && spec.effects.is_empty() {
        out.push("effects: what it may do outside; nothing but these words tells the user");
    }
    if spec.work.act.is_some() && spec.work.verify.is_none() {
        out.push("work.verify: without it a write that broke off waits for the user");
    }
    if spec.trigger == Trigger::Event && spec.about.trim().is_empty() {
        out.push("about: who hands it its events");
    }
    out
}

#[cfg(test)]
#[path = "place_tests.rs"]
pub(crate) mod tests;
