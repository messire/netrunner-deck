use super::*;

/// The parameters of `create` with a life, for tests that are not about it.
pub(crate) fn alive(method: &str, mut params: Value) -> Value {
    let spec = &mut params["spec"];
    if method == "create" && spec["contract"] == 2 && spec["life"].is_null() {
        spec["life"] = json!({ "kind": "persistent" });
    }
    params
}

/// Git may check a file out with Windows' line ends.
static PAGE: std::sync::LazyLock<String> =
    std::sync::LazyLock::new(|| lf(include_str!("../../../../docs/constructs.md")));

fn lf(text: &str) -> String {
    text.replace("\r\n", "\n")
}

/// Every whole `bot.json` the page shows, with the folders this system has.
fn examples() -> Vec<Value> {
    let blocks = PAGE.split("```json\n").skip(1);
    let here = if cfg!(windows) {
        "\"C:/home/me/"
    } else {
        "\"/home/me/"
    };
    blocks
        .map(|b| b.replace("\"/home/me/", here))
        .filter_map(|b| serde_json::from_str::<Value>(b.split("```").next()?).ok())
        .filter(|v| v.get("contract").is_some())
        .collect()
}

fn example(name: &str) -> Spec {
    let found = examples().into_iter().find(|v| v["name"] == name);
    Spec::parse(found.unwrap_or_else(|| panic!("{name} is not on the page"))).unwrap()
}

#[test]
fn every_example_of_the_page_is_a_bot_that_may_be_made() {
    let all = examples();
    assert!(all.len() >= 6, "{}", all.len());
    for v in all {
        let spec = Spec::parse(v.clone()).unwrap_or_else(|e| panic!("{e}: {v}"));
        assert_eq!(no_life(&spec), None, "{}", spec.name);
        // The same without its life is refused, and the refusal is the choice.
        let mut less = v;
        less.as_object_mut().unwrap().remove("life");
        less["work"].as_object_mut().unwrap().remove("done");
        let why = no_life(&Spec::parse(less).unwrap()).unwrap();
        for word in ["worker", "`once`", "`until`", "`deadline`", "`persistent`"] {
            assert!(why.contains(word), "{word}");
        }
    }
}

#[test]
fn the_four_wishes_of_the_issue_have_one_answer_on_the_page() {
    use crate::spec::LifeKind::*;
    for row in [
        "no bot: one look",
        "| `until`; `check`",
        "| `deadline`; a script",
        "| `persistent`; `live`",
    ] {
        assert!(PAGE.contains(row), "{row}");
    }
    let pr = example("PR 12 until deployed");
    assert_eq!((pr.life().kind, pr.work.done.is_some()), (Until, true));
    let shop = example("Shop watch");
    assert_eq!(
        (shop.life().kind, shop.work.agent.is_none()),
        (Deadline, true)
    );
    let slack = example("Support answers");
    assert_eq!(
        (slack.life().kind, slack.whole().is_some()),
        (Persistent, true)
    );
    for s in [&pr, &shop, &slack] {
        assert_eq!(unsaid(s), Vec::<&str>::new(), "{}", s.name);
    }
    // MAIN sends whoever makes one to this page and decides nothing itself.
    let main = deck_agent_text();
    assert!(main.contains("the wish word for word") && main.contains("decides by that alone"));
    assert!(!main.contains("persistent") && !main.contains("deadline"));
}

/// MAIN's text: from the file, as this crate does not know that one.
fn deck_agent_text() -> String {
    let all = lf(include_str!("../../deck-agent/src/orchestra.rs"));
    let from = all.find("pub fn main_prompt").unwrap();
    let to = from + all[from..].find("\n}\n").unwrap();
    all[from..to].replace("\\\n", "")
}

/// What the page demands of others, it does itself: a bot of it that asks the
/// model by its time alone says so beside it.
#[test]
fn the_examples_ask_the_model_only_for_work_or_say_what_they_cost() {
    let costs = |name: &str| crate::wakes::wakes(&example(name)).idle_calls_per_day;
    for free in [
        "PR 12 until deployed",
        "Shop watch",
        "Support answers",
        "PR Reviewer",
        "Atlas",
    ] {
        assert_eq!(costs(free), 0, "{free}");
    }
    assert_eq!(costs("Review Bot"), 48);
    assert!(PAGE.contains("this one 48 times a day"));
    // The way without a check that the page names for `Support answers`.
    let mut s = example("Support answers");
    (s.work.check, s.queue) = (None, None);
    assert_eq!(crate::wakes::wakes(&s).idle_calls_per_day, 50);
    s.trigger = Trigger::Cron {
        cron: "*/30 9-17 * * 1-5".into(),
        tz: None,
    };
    assert_eq!(crate::wakes::wakes(&s).idle_calls_per_day, 18);
}

#[test]
fn a_repeated_wish_has_the_key_of_the_first() {
    let a = example("Support answers");
    let mut b = a.clone();
    b.name = "  SUPPORT answers ".into();
    b.about = "said in another chat".into();
    b.trigger = Trigger::Interval { every_s: 600 };
    assert_eq!(request_key(&a), request_key(&b));
    b.effects = vec!["answers in threads of the channel sales".into()];
    assert_ne!(request_key(&a), request_key(&b));
}

#[test]
fn what_is_similar_is_said_with_the_reason() {
    let pr = example("PR 12 until deployed");
    let mut other = example("Shop watch");
    assert_eq!(like(&pr, &other), ["does slack.post in C0MINE too"]);
    other.permissions.actions.clear();
    assert!(like(&pr, &other).is_empty());
    other.life = pr.life.clone();
    other.life.as_mut().unwrap().id = Some("ACME/app#12 ".into());
    assert_eq!(like(&pr, &other), ["follows acme/app#12 of github too"]);
    // Two that say nothing of themselves are not the same.
    let bare = |name: &str| {
        Spec::parse(json!({ "contract": 1, "name": name, "trigger": { "kind": "live" }, "work": { "check": ["python3", "x.py"] } })).unwrap()
    };
    assert!(like(&bare("a"), &bare("b")).is_empty());
    assert_eq!(like(&bare("a"), &bare("A")), ["has the same name"]);
    let (mut a, mut b) = (bare("a"), bare("b"));
    (a.config, b.config) = (json!({ "repo": "acme/app" }), json!({ "repo": "acme/app" }));
    assert!(like(&a, &b).contains(&"works with the same config".to_string()));
}

fn at(name: &str, more: Value) -> Value {
    let mut node = json!({
        "contract": 1, "contracts": [1, 2], "features": FEATURES, "programs_allowed": true,
        "programs": ["python3"], "agent": true, "load": { "cpu": 0.5, "over": null },
    });
    for (k, v) in more.as_object().unwrap() {
        node[k] = v.clone();
    }
    json!({ "name": name, "online": true, "here": name == "Atlas", "node": node })
}

#[test]
fn the_node_is_the_users_order_then_the_least_load() {
    let spec = example("Shop watch");
    let pick = |nodes: &[Value], prefer: &[&str]| {
        let prefer: Vec<String> = prefer.iter().map(|p| p.to_string()).collect();
        choose(&json!(nodes), &prefer, Some(&spec))
    };
    let busy = at("Atlas", json!({ "load": { "cpu": 0.9, "over": null } }));
    let calm = at(
        "Borea",
        json!({ "load": { "cpu": 0.1, "over": null }, "data": "nothing of customers" }),
    );
    let old = at("Cora", json!({ "contracts": null, "features": null }));
    let bare = at(
        "Dune",
        json!({ "programs": [], "load": { "cpu": 0.0, "over": null } }),
    );
    let off = json!({ "name": "Etna", "online": false, "reason": "it is off" });
    let all = [busy.clone(), calm.clone(), old, bare, off];

    let v = pick(&all, &[]);
    assert_eq!(
        (&v["choice"]["node"], &v["choice"]["data"]),
        (&json!("Borea"), &json!("nothing of customers"))
    );
    let whys: Vec<&Value> = v["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|n| n["fits"] == false)
        .collect();
    assert_eq!(whys.len(), 3);
    let text = json!(whys).to_string();
    for why in [
        "does not know contract 2",
        "python3 is not there",
        "it is off",
    ] {
        assert!(text.contains(why), "{why}: {text}");
    }
    // The user's order wins over the load, but not over what fits.
    assert_eq!(
        pick(&all, &["etna", "atlas", "borea"])["choice"]["node"],
        "Atlas"
    );
    // One that is overloaded comes after one that is not.
    let over = at(
        "Fuji",
        json!({ "load": { "cpu": 0.0, "over": "its memory" } }),
    );
    assert_eq!(pick(&[over, busy.clone()], &[])["choice"]["node"], "Atlas");
    assert_eq!(
        pick(&[busy], &[])["choice"]["why"],
        "the only one that fits"
    );
    assert!(pick(&[], &[])["choice"].is_null());
}

#[test]
fn a_session_is_told_what_its_work_is_measured_by() {
    let told = purpose(&example("Support answers")).unwrap();
    for part in ["Every question", "one answer of the bot", "nowhere else"] {
        assert!(told.contains(part), "{part}");
    }
    let mut bare = example("Support answers");
    (bare.goal, bare.accept, bare.effects) = (None, Vec::new(), Vec::new());
    assert_eq!(purpose(&bare), None);
}

#[test]
fn a_node_that_has_the_bot_already_wins() {
    let spec = example("Shop watch");
    let told = |id: &str, ms: u64, ended: bool, change: &dyn Fn(&mut Spec)| {
        let mut had = spec.clone();
        change(&mut had);
        tell(id, ms, ended, &had)
    };
    let with = |name: &str, cpu: f64, bots: Value| {
        at(
            name,
            json!({ "load": { "cpu": cpu, "over": null }, "bots": bots }),
        )
    };
    let pick = |nodes: &[&Value], prefer: &[&str]| {
        let prefer: Vec<String> = prefer.iter().map(|p| p.to_string()).collect();
        choose(&json!(nodes), &prefer, Some(&spec))
    };
    let renamed = |s: &mut Spec| s.name = "Another".into();
    let only_target = |s: &mut Spec| {
        s.name = "Another".into();
        s.config = json!({ "url": "https://b.example" });
    };
    let calm = with("Atlas", 0.0, json!([]));
    let busy = with("Borea", 0.9, json!([told("bot-1", 5, false, &renamed)]));

    // Against the load and the user's order; what would be without it is said.
    let v = pick(&[&calm, &busy], &["atlas"]);
    assert_eq!(
        (&v["choice"]["node"], &v["choice"]["bot"]),
        (&json!("Borea"), &json!("bot-1")),
        "{v}"
    );
    assert_eq!(v["otherwise"]["node"], "Atlas");
    let borea = v["nodes"].as_array().unwrap().iter();
    let borea = borea.clone().find(|n| n["name"] == "Borea").unwrap();
    assert_eq!(borea["similar"][0]["same"], true);
    assert_eq!(borea["similar"][0]["why"][0], "does the same");
    assert!(borea["node"].get("bots").is_none(), "{borea}");
    assert_eq!(v["not_checked"], json!([]));

    // One with the same target only is similar; the same one goes before it,
    // and of two the elder, wherever the bot itself could be made.
    let near = with("Cora", 0.1, json!([told("bot-2", 1, false, &only_target)]));
    let v = pick(&[&calm, &near], &[]);
    assert_eq!(v["choice"]["bot"], "bot-2");
    assert!(v["choice"]["why"].as_str().unwrap().contains("otherwise"));
    let mut elder = with("Dune", 0.9, json!([told("bot-3", 2, false, &renamed)]));
    elder["node"]["programs"] = json!([]);
    let v = pick(&[&near, &busy, &elder], &[]);
    assert_eq!(v["choice"]["bot"], "bot-3", "{v}");

    // One that ended is told and holds nobody back.
    let over = with("Etna", 0.9, json!([told("bot-4", 1, true, &renamed)]));
    let v = pick(&[&calm, &over], &[]);
    assert_eq!(v["choice"]["node"], "Atlas");
    assert_eq!(v["nodes"][1]["similar"][0]["ended"], true);
}

#[test]
fn a_node_whose_bots_are_not_known_is_named() {
    let old = at("Borea", json!({}));
    let off = json!({ "name": "Cora", "online": false, "reason": "it is off" });
    let mut slow = at("Dune", json!({ "bots": [] }));
    slow["bots_old"] = json!("it did not answer in time");
    let nodes = json!([at("Atlas", json!({ "bots": [] })), old, off, slow]);
    let v = choose(&nodes, &[], Some(&example("Shop watch")));
    let mut said: Vec<String> = (v["not_checked"].as_array().unwrap().iter())
        .map(|n| format!("{}: {}", n["node"], n["why"]))
        .collect();
    said.sort();
    assert_eq!(said.len(), 3, "{said:?}");
    assert!(said[0].contains("Borea") && said[0].contains("too old"));
    assert!(said[1].contains("Cora") && said[1].contains("it is off"));
    assert!(said[2].contains("Dune") && said[2].contains("in time"));
    // Without a bot there is nothing to compare.
    assert!(choose(&nodes, &[], None).get("not_checked").is_none());
}

#[test]
fn another_node_hears_no_text_of_a_bot() {
    let spec = example("Support answers");
    let told = tell("bot-1", 5, false, &spec);
    assert_eq!(told["digest"], spec.identity());
    let text = told.to_string().to_lowercase();
    for word in ["support", "channel", "slack", "answer"] {
        assert!(!text.contains(word), "{word}: {text}");
    }
}

#[test]
fn the_page_says_that_every_node_is_looked_at_first() {
    let steps = PAGE.split("\n4. **Where?**").collect::<Vec<_>>();
    let third = steps[0].split("\n3. ").last().unwrap();
    for word in [
        "construct nodes DIR",
        "every node",
        "not_checked",
        "offline",
    ] {
        assert!(third.contains(word), "{word}");
    }
    assert!(steps[1].contains("A node that has the same or a similar bot wins"));
}
