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
        (crate::confirm::does(spec), "confirm"),
        (
            spec.whole().is_some_and(|(a, _)| a.harness.is_some()),
            "harness",
        ),
        (crate::first::has(spec), "first"),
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
/// Before all that a node wins whose bot is the same or alike (`similar`);
/// `otherwise` is the choice for a duty of its own. `not_checked`: the nodes
/// whose bots are not known, and why.
pub fn choose(nodes: &Value, prefer: &[String], spec: Option<&Spec>) -> Value {
    let same = |a: &str, b: &str| a.trim().to_lowercase() == b.trim().to_lowercase();
    let mut all: Vec<(Value, usize, bool, f64)> = Vec::new();
    let mut not_checked = Vec::new();
    for n in nodes.as_array().into_iter().flatten() {
        let mut n = n.clone();
        let name = n["name"].as_str().unwrap_or("").to_string();
        let id = n["id"].as_str().unwrap_or("").to_string();
        let mut why = Vec::new();
        // Marks are for programs; whoever reads this gets what follows from them.
        let bots = n["node"].as_object_mut().and_then(|o| o.remove("bots"));
        let old = n.as_object_mut().and_then(|o| o.remove("bots_old"));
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
        if let Some(spec) = spec {
            let bots = bots.as_ref().and_then(Value::as_array);
            let similar = alike(bots.map_or(&[], Vec::as_slice), spec);
            if !similar.is_empty() {
                n["similar"] = json!(similar);
            }
            let unknown = if n["online"] != true || !n["node"].is_object() {
                why.first().cloned()
            } else if bots.is_none() {
                Some("its deck-server is too old to tell its bots".into())
            } else {
                old.and_then(|o| Some(o.as_str()?.to_string()))
            };
            if let Some(why) = unknown {
                not_checked.push(json!({ "node": n["name"], "why": why }));
            }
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
    // One that ended does nothing: it is told, but no reason to go there. Of
    // several that are the same the eldest counts, as everywhere.
    let mut there: Vec<(&Value, &Value)> = (all.iter())
        .flat_map(|(n, ..)| {
            let bots = n["similar"].as_array().into_iter().flatten();
            bots.map(move |b| (n, b))
        })
        .filter(|(n, b)| b["ended"] != true && (b["same"] == true || n["fits"] == true))
        .collect();
    there.sort_by_key(|(_, b)| match b["same"] == true {
        true => (0, b["created_ms"].as_u64()),
        false => (1, None),
    });
    let had = there.first().map(|(n, b)| {
        let why = if b["same"] == true {
            "this bot is there already: change that one, make no second"
        } else {
            "a bot there does some of it: extend that one; only for a duty of its own take `otherwise`"
        };
        json!({ "node": n["name"], "here": n["here"] == true, "why": why, "bot": b["id"], "data": n["node"]["data"] })
    });
    let mut out = match had {
        Some(had) => json!({ "choice": had, "otherwise": choice }),
        None => json!({ "choice": choice }),
    };
    if spec.is_some() {
        out["not_checked"] = json!(not_checked);
    }
    out["nodes"] = all.into_iter().map(|n| n.0).collect();
    out
}

fn plain(text: &str) -> String {
    text.trim().to_lowercase()
}

/// What a bot is compared by: each as a name, and how it sounds in words when
/// another has it too. `like`, `similar` and the comparison across nodes all
/// go by this.
fn traits(s: &Spec) -> Vec<(String, String)> {
    let mut out = Vec::new();
    if says_something(s) {
        out.push((format!("{SAME}{}", s.identity()), "does the same".into()));
    }
    let life = s.life();
    if let (Some(source), Some(id)) = (life.source.as_deref(), life.id.as_deref()) {
        let (source, id) = (plain(source), plain(id));
        out.push((
            json!(["thing", source, id]).to_string(),
            format!("follows {id} of {source} too"),
        ));
    }
    for a in &s.permissions.actions {
        out.push((
            json!(["action", plain(&a.kind), plain(&a.target)]).to_string(),
            format!("does {} in {} too", a.kind, a.target),
        ));
    }
    for e in &s.effects {
        out.push((
            json!(["effect", plain(e)]).to_string(),
            format!("has the same effect: {e}"),
        ));
    }
    // One that only looks has no action to go by; what it looks at is here.
    if !(s.config.is_null() || s.config == json!({})) {
        out.push((
            json!(["config", s.config]).to_string(),
            "works with the same config".into(),
        ));
    }
    out.push((
        format!("{NAME}{}", plain(&s.name)),
        "has the same name".into(),
    ));
    out
}

const SAME: &str = "same:";
const NAME: &str = "name:";

/// How `had` is like the new `spec`, in words; empty: it is not.
pub fn like(had: &Spec, spec: &Spec) -> Vec<String> {
    let had = traits(had);
    let all = traits(spec).into_iter();
    all.filter(|(t, _)| had.iter().any(|(h, _)| h == t))
        .map(|(_, why)| why)
        .collect()
}

/// A trait as another node hears it: equal ones are seen, what it says is not.
fn mark(name: &str) -> String {
    crate::digest(name.as_bytes())[..16].into()
}

/// A bot as `node` tells it to the user's other nodes: enough to see that a
/// new one would be the same or alike, and none of its text.
pub fn tell(id: &str, created_ms: u64, ended: bool, spec: &Spec) -> Value {
    let marks: Vec<String> = traits(spec).iter().map(|(t, _)| mark(t)).collect();
    json!({ "id": id, "created_ms": created_ms, "ended": ended, "digest": spec.identity(), "marks": marks })
}

/// Which of the `bots` a node told do some of what `spec` would. `same`: made
/// there, `spec` would be no new bot.
fn alike(bots: &[Value], spec: &Spec) -> Vec<Value> {
    let mine = traits(spec);
    let of = |b: &Value| {
        let marks = b["marks"].as_array()?;
        let hit: Vec<_> = (mine.iter())
            .filter(|(t, _)| marks.iter().any(|m| *m == mark(t)))
            .collect();
        let same = |t: &str| t.starts_with(SAME) || t.starts_with(NAME);
        (!hit.is_empty()).then(|| {
            json!({
                "id": b["id"], "created_ms": b["created_ms"], "ended": b["ended"] == true,
                "same": hit.iter().any(|(t, _)| same(t)),
                "why": hit.iter().map(|(_, why)| why).collect::<Vec<_>>(),
            })
        })
    };
    bots.iter().filter_map(of).collect()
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
