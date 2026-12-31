//! What could make a bot that exists cheaper (#229), worked out from what its
//! node noted anyway: the names its sessions used, its history and its spec.
//! Pure, and no model is asked. A draft only takes away what is at hand; what
//! has to be true of the work (accept, verify, limits, connectors) stays word
//! for word. That something was not seen never means that it is not needed.

use std::collections::BTreeSet;

use serde::Serialize;
use serde_json::{json, Value};

use crate::spec::{Harness, Spec};
use crate::store::RunRecord;
use crate::used;
use crate::wakes::wakes;

/// So many sessions and days of one version, or there is no draft.
pub const RUNS: u32 = 20;
pub const DAYS: u64 = 7;
const DAY_MS: u64 = 86_400_000;
/// Used in fewer than one of so many sessions: a rare case.
const RARE: u32 = 10;
/// What a session has at hand besides, to say what was not seen.
const COMMON: [&str; 8] = [
    "Agent", "Bash", "Edit", "Glob", "Grep", "Read", "WebFetch", "Write",
];
/// So much of instructions a profile takes.
const INSTRUCTIONS_MAX: u64 = 64 * 1024;

pub struct Facts {
    pub spec: Spec,
    pub version: u32,
    pub revision: u64,
    /// It works by the rules of before (`store::as_before`).
    pub before: bool,
    pub used: used::State,
    pub history: Vec<RunRecord>,
    /// What a session reads by itself in its workspace, with the size.
    pub instructions: Vec<(String, u64)>,
    /// And of the project's from above or beside the workspace.
    pub beyond: Vec<String>,
    pub now_ms: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Is {
    /// There is a draft.
    Draft,
    /// Something to do, but by hand.
    Words,
    /// Too little is known.
    Gaps,
    Nothing,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct From {
    pub version: u32,
    pub revision: u64,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Advice {
    /// The same as long as the version and what is advised are.
    pub id: String,
    pub is: Is,
    pub from: From,
    /// The whole spec, to be tried and compared; never applied by itself.
    pub draft: Option<Spec>,
    pub changes: Vec<String>,
    /// What can be done by hand: a program that looks first, no tools at all.
    pub words: Vec<String>,
    pub basis: Vec<String>,
    pub risks: Vec<String>,
    pub gaps: Vec<String>,
}

fn list<T: AsRef<str>>(names: impl IntoIterator<Item = T>) -> String {
    let all: Vec<String> = names.into_iter().map(|n| n.as_ref().to_string()).collect();
    all.join(", ")
}

/// A server of claude.ai, as `connectors` names it.
fn of_claude(server: &str) -> Option<String> {
    if server.starts_with("claude.ai ") {
        return Some(server.into());
    }
    let name = server.strip_prefix("claude_ai_")?;
    Some(format!("claude.ai {}", name.replace('_', " ")))
}

/// Are they the same server? Tools name it without its spaces and dots.
pub(crate) fn same_server(a: &str, b: &str) -> bool {
    let plain = |s: &str| s.replace(|c: char| !c.is_ascii_alphanumeric() && c != '-', "_");
    plain(a) == plain(b)
}

/// What a session of the bot reads, in the middle of the last ones.
fn tokens(history: &[RunRecord], version: u32) -> Option<(usize, u64)> {
    let of = |r: &RunRecord| {
        let n = |k: &str| r.cost[k].as_u64().unwrap_or(0);
        n("in") + n("cache_read") + n("cache_write")
    };
    let own = history.iter().rev().filter(|r| r.version == version);
    let mut all: Vec<u64> = own.map(of).filter(|n| *n > 0).take(20).collect();
    all.sort_unstable();
    all.get(all.len() / 2).map(|n| (all.len(), *n))
}

/// By its time alone it asks the model: how often that was for nothing.
fn signal(f: &Facts, out: &mut Advice) {
    let calls = wakes(&f.spec).idle_calls_per_day;
    if calls == 0 {
        return;
    }
    let own = || f.history.iter().filter(|r| r.version == f.version && r.ok);
    let of = |kind: &str| {
        own()
            .filter(|r| r.kind == kind)
            .map(|r| r.times)
            .sum::<u32>()
    };
    let (idle, work) = (of("check"), of("work"));
    let rounds = idle + work;
    if rounds < RUNS {
        out.gaps.push(format!(
            "how often it is asked for nothing: {rounds} of {RUNS} rounds of this version are in its history"
        ));
        return;
    }
    out.basis.push(format!(
        "{idle} of its last {rounds} rounds asked the model and found nothing to do"
    ));
    if idle > 0 {
        out.words.push(format!(
            "A program that looks first (`work.check`) would ask the model only when there is work; now it is asked up to {calls} \
times a day, also when nothing changed. Somebody has to write that program, so this is no draft."
        ));
    }
}

/// The least that everything seen, and everything named, still fits in.
fn profile(f: &Facts, out: &mut Advice) {
    let Some((agent, _)) = f.spec.whole() else {
        return;
    };
    let u = &f.used;
    let its = u.version == f.version;
    let (runs, days) = if its {
        (u.runs, f.now_ms.saturating_sub(u.since_ms) / DAY_MS)
    } else {
        (0, 0)
    };
    if runs > 0 {
        out.basis.push(format!(
            "{runs} sessions of version {} in {days} days came to their end",
            f.version
        ));
        let mut names: Vec<_> = u.names.iter().collect();
        names.sort_by_key(|(name, n)| (std::cmp::Reverse(n.runs), name.as_str()));
        if names.is_empty() {
            out.basis.push("none of them used a tool".into());
        } else {
            let said = names
                .iter()
                .take(40)
                .map(|(n, x)| format!("{n} {}", x.runs));
            out.basis
                .push(format!("used, in so many of them: {}", list(said)));
        }
    }
    if let Some((n, middle)) = tokens(&f.history, f.version) {
        out.basis.push(format!(
            "one of its sessions reads about {middle} tokens (the middle of the last {n})"
        ));
    }
    let unseen = |has: &BTreeSet<String>| {
        let all = COMMON.iter().filter(|t| !has.contains(**t));
        list(all)
    };
    if let Some(h) = &agent.harness {
        // An owner's own choice: it is told what was seen, and nothing is taken away.
        let named = h.tools.iter().flatten().chain(&h.needs);
        let quiet: Vec<&String> = named.filter(|n| !u.names.contains_key(*n)).collect();
        if runs >= RUNS && !quiet.is_empty() {
            out.basis.push(format!(
                "it has a harness of its own. Of that, not seen in {runs} sessions: {}. Its owner named them, so they stay",
                list(quiet)
            ));
        }
        if runs < RUNS {
            out.gaps.push(format!(
                "what it uses of its harness: {runs} of {RUNS} sessions of version {} are known",
                f.version
            ));
        }
        return;
    }
    if runs < RUNS || days < DAYS {
        out.gaps.push(format!(
            "which tools and Skills it uses: {runs} of {RUNS} sessions and {days} of {DAYS} days of version {} are known",
            f.version
        ));
        return;
    }
    if u.more {
        out.gaps
            .push("it used more names than are kept, so nobody knows all of them".into());
        return;
    }

    let mut all: BTreeSet<String> = u.names.keys().chain(&u.named).cloned().collect();
    if let Some(c) = agent.command() {
        if !all.contains(&format!("skill/{c}")) {
            all.insert(format!("command/{c}"));
        }
    }
    let mut connectors = agent.connectors.clone();
    let (mut tools, mut needs) = (BTreeSet::new(), BTreeSet::new());
    for name in all {
        match name.split_once('/') {
            None => {
                tools.insert(name);
            }
            Some(("mcp", s)) if connectors.iter().any(|c| same_server(c, s)) => {}
            Some(("mcp", s)) if of_claude(s).is_some() => connectors.extend(of_claude(s)),
            Some((_, id)) if id.contains(':') => {
                out.gaps.push(format!(
                    "{name} belongs to a plugin, and a harness of its own cannot name it: without it the bot would not work"
                ));
            }
            // Claude Code's own: it comes with the tool.
            Some(("agent", own)) if crate::profile::OWN_AGENTS.contains(&own) => {
                tools.insert("Agent".into());
            }
            Some((kind, _)) => {
                match kind {
                    "skill" => tools.insert("Skill".into()),
                    "agent" => tools.insert("Agent".into()),
                    _ => false,
                };
                needs.insert(name);
            }
        }
    }
    if !out.gaps.is_empty() {
        return;
    }
    let size: u64 = f.instructions.iter().map(|(_, n)| n).sum();
    if size > INSTRUCTIONS_MAX {
        out.gaps.push(format!(
            "the instructions of its folder have {size} bytes, more than a harness of its own takes ({INSTRUCTIONS_MAX}): shorten them first"
        ));
        return;
    }

    let harness = Harness {
        tools: Some(tools.iter().cloned().collect()),
        needs: needs.iter().cloned().collect(),
        instructions: f.instructions.iter().map(|(p, _)| p.clone()).collect(),
    };
    let mut draft = f.spec.clone();
    draft.contract = crate::NEWEST;
    let step = draft.work.agent.as_mut().expect("it is a whole one");
    let none = "none".to_string();
    let or_none = |s: String| if s.is_empty() { none.clone() } else { s };
    out.changes.push(format!(
        "Claude Code's own tools: {} (now: all of them)",
        or_none(list(&tools))
    ));
    out.changes.push(format!(
        "Skills, agents, commands and servers: {} (now: everything the user has there)",
        or_none(list(&needs))
    ));
    out.changes.push(format!(
        "instructions it is given: {} (now: also the user's own and memory)",
        or_none(list(&harness.instructions))
    ));
    if connectors != agent.connectors {
        out.changes.push(format!(
            "connectors it cannot do without: {}",
            list(&connectors)
        ));
    }
    if f.spec.contract < crate::NEWEST {
        out.changes.push(format!(
            "contract {} becomes {}",
            f.spec.contract,
            crate::NEWEST
        ));
    }
    if u.names.is_empty() && f.spec.queue.is_none() {
        out.words.push(
            "It used no tool at all. When a program collects what it needs, a question to the model without `workspace` does the same with far less."
                .into(),
        );
    }

    if !f.beyond.is_empty() {
        out.risks.push(format!(
            "it reads these too now, and the draft cannot name them, because they are not in its workspace: {}. What of them it has \
to keep to goes into its prompt or a file of the workspace first",
            list(&f.beyond)
        ));
    }
    let rare: Vec<String> = (u.names.iter())
        .filter(|(_, n)| n.runs.saturating_mul(RARE) <= runs)
        .map(|(name, n)| format!("{name} ({} of {runs})", n.runs))
        .collect();
    if !rare.is_empty() {
        out.risks.push(format!(
            "rarely used, and kept: {}. Other rare cases may not have come up yet",
            list(rare)
        ));
    }
    let only_named: Vec<&String> = (u.named.iter())
        .filter(|n| !u.names.contains_key(*n))
        .collect();
    if !only_named.is_empty() {
        out.risks.push(format!(
            "not seen in {runs} sessions, but the bot's own words name it, so it is kept: {}",
            list(only_named)
        ));
    }
    let quiet = unseen(&tools);
    if !quiet.is_empty() {
        out.risks.push(format!(
            "not seen in {runs} sessions, and not in the draft: {quiet}. That does not show that it never needs them"
        ));
    }
    if needs.iter().any(|n| !n.starts_with("mcp/")) {
        out.risks.push(
            "what a Skill, agent or command names only in its own text was not looked at; what it declares as needed comes along"
                .into(),
        );
    }
    out.risks.push(
        "the user's own CLAUDE.md, rules and memory are not there any more, nor the hooks of the user and the project: what the bot needs of them has to go into its prompt"
            .into(),
    );
    if f.before {
        out.risks.push(
            "it works by the rules of before now. A new version goes by those of today: what ICE asks about waits for the user"
                .into(),
        );
    }
    step.connectors = connectors;
    step.harness = Some(harness);
    if let Err(why) = draft.check() {
        out.gaps
            .push(format!("the draft would not be a valid bot: {why}"));
        return;
    }
    out.draft = Some(draft);
}

pub fn advise(f: &Facts) -> Advice {
    let mut out = Advice {
        id: String::new(),
        is: Is::Nothing,
        from: From {
            version: f.version,
            revision: f.revision,
        },
        draft: None,
        changes: Vec::new(),
        words: Vec::new(),
        basis: Vec::new(),
        risks: Vec::new(),
        gaps: Vec::new(),
    };
    profile(f, &mut out);
    if out.draft.is_none() {
        (out.changes, out.risks) = Default::default();
    }
    signal(f, &mut out);
    out.is = match () {
        () if out.draft.is_some() => Is::Draft,
        () if !out.words.is_empty() => Is::Words,
        () if !out.gaps.is_empty() => Is::Gaps,
        () => Is::Nothing,
    };
    let what: Value = json!([f.version, out.is, out.draft, out.words]);
    out.id = crate::digest(what.to_string().as_bytes())[..12].into();
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOW: u64 = 1_800_000_000_000;

    fn facts(more: Value, used: &[(&str, u32)], runs: u32, days: u64) -> Facts {
        let mut s = json!({
            "contract": 2, "name": "Atlas", "life": { "kind": "persistent" },
            "trigger": { "kind": "interval", "every_s": 3600 }, "queue": {},
            "work": { "check": ["sh", "c"], "verify": ["sh", "v"],
                "agent": { "prompt": "/review it", "workspace": std::env::temp_dir(), "connectors": ["docs"] } },
            "accept": ["every change has a review"], "limits": { "ai_per_day": 30 },
        });
        for (k, v) in more.as_object().unwrap() {
            s[k] = v.clone();
        }
        let names = used.iter().map(|(n, runs)| {
            let n_runs = used::Name {
                runs: *runs,
                last_ms: NOW,
            };
            (n.to_string(), n_runs)
        });
        Facts {
            spec: Spec::parse(s).unwrap(),
            version: 3,
            revision: 9,
            before: false,
            used: used::State {
                version: 3,
                since_ms: NOW - days * DAY_MS,
                runs,
                names: names.collect(),
                ..Default::default()
            },
            history: Vec::new(),
            instructions: vec![("CLAUDE.md".into(), 100)],
            beyond: vec!["/srv/acme/CLAUDE.md".into()],
            now_ms: NOW,
        }
    }

    #[test]
    fn with_enough_seen_the_draft_holds_it_all_and_leaves_the_rest_of_the_bot_alone() {
        let used = [
            ("Read", 40),
            ("skill/review", 40),
            ("agent/helper", 12),
            ("mcp/docs", 30),
            ("mcp/wiki", 8),
            ("mcp/claude_ai_Slack", 9),
        ];
        let f = facts(json!({}), &used, 40, 12);
        let a = advise(&f);
        assert_eq!((a.is, a.from.version, a.from.revision), (Is::Draft, 3, 9));
        let draft = a.draft.unwrap();
        let agent = draft.work.agent.clone().unwrap();
        let h = agent.harness.unwrap();
        assert_eq!(h.tools.unwrap(), ["Agent", "Read", "Skill"]);
        assert_eq!(h.needs, ["agent/helper", "mcp/wiki", "skill/review"]);
        assert_eq!(h.instructions, ["CLAUDE.md"]);
        assert_eq!(agent.connectors, ["docs", "claude.ai Slack"]);
        // What must be true of its work is what it was.
        let mut back = draft.clone();
        let step = back.work.agent.as_mut().unwrap();
        (step.harness, step.connectors) = (None, vec!["docs".into()]);
        assert_eq!(back, f.spec);
        assert!(f
            .spec
            .gains(&Default::default(), &draft, &Default::default())
            .is_empty());
        assert!(a.basis[0].contains("40 sessions of version 3 in 12 days"));
        let not_seen = a.risks.iter().find(|r| r.contains("Bash")).unwrap();
        assert!(not_seen.contains("does not show that it never needs them"));
        let beyond = |r: &&String| r.contains("/srv/acme/CLAUDE.md");
        assert!(a.risks.iter().any(|r| beyond(&r)));
    }

    #[test]
    fn claude_code_s_own_agents_come_with_the_tool_and_are_no_need() {
        let used = [("Read", 40), ("agent/Explore", 9), ("agent/helper", 9)];
        let a = advise(&facts(json!({}), &used, 40, 12));
        let h = a.draft.unwrap().work.agent.unwrap().harness.unwrap();
        assert!(h.tools.unwrap().contains(&"Agent".to_string()));
        assert!(h.needs.contains(&"agent/helper".to_string()));
        assert!(!h.needs.iter().any(|n| n.contains("Explore")));
    }

    #[test]
    fn with_too_little_seen_there_is_no_draft_and_the_gap_is_named() {
        for (runs, days) in [(19, 30), (200, 6), (0, 0)] {
            let a = advise(&facts(json!({}), &[("Read", runs)], runs, days));
            assert_eq!((a.is, a.draft), (Is::Gaps, None), "{runs} {days}");
            assert!(a.risks.is_empty() && a.changes.is_empty());
            assert!(a.gaps[0].contains(&format!("{runs} of 20 sessions and {days} of 7 days")));
        }
        // What was seen of another version says nothing of this one.
        let mut f = facts(json!({}), &[("Read", 90)], 90, 90);
        f.version = 4;
        assert!(advise(&f).gaps[0].contains("0 of 20"));
        let plugin = facts(json!({}), &[("skill/kit:look", 40)], 40, 12);
        assert!(advise(&plugin).gaps[0].contains("belongs to a plugin"));
    }

    #[test]
    fn what_is_rare_or_only_named_is_kept_and_said_to_be_a_risk() {
        let mut f = facts(json!({}), &[("Read", 60), ("Bash", 1)], 60, 30);
        f.used.named = ["Write", "skill/deploy"].map(String::from).into();
        let a = advise(&f);
        let h = a.draft.unwrap().work.agent.unwrap().harness.unwrap();
        assert_eq!(h.tools.unwrap(), ["Bash", "Read", "Skill", "Write"]);
        assert_eq!(h.needs, ["command/review", "skill/deploy"]);
        let risks = a.risks.join("\n");
        assert!(
            risks.contains("rarely used, and kept: Bash (1 of 60)"),
            "{risks}"
        );
        assert!(
            risks.contains("so it is kept: Write, skill/deploy"),
            "{risks}"
        );
        assert!(!risks.contains("unneeded") && !risks.contains("not needed"));
    }

    #[test]
    fn an_owner_s_own_profile_stays_and_a_refusal_holds_until_the_advice_is_another() {
        let mut agent = facts(json!({}), &[], 0, 0).spec.work.agent.unwrap();
        agent.harness = Some(Harness {
            tools: Some(vec!["Read".into(), "Bash".into()]),
            ..Default::default()
        });
        let own = json!({ "work": { "check": ["sh", "c"], "agent": agent } });
        let a = advise(&facts(own, &[("Read", 40)], 40, 12));
        assert_eq!((a.is, a.draft), (Is::Nothing, None));
        assert!(a
            .basis
            .iter()
            .any(|b| b.contains("not seen in 40 sessions: Bash")));

        let one = advise(&facts(json!({}), &[("Read", 40)], 40, 12));
        let more_runs = advise(&facts(json!({}), &[("Read", 50)], 50, 13));
        let more_used = advise(&facts(json!({}), &[("Read", 50), ("Grep", 9)], 50, 13));
        assert_eq!(one.id, more_runs.id);
        assert_ne!(one.id, more_used.id);
    }

    #[test]
    fn a_bot_asked_by_its_time_alone_is_told_of_a_program_that_looks_first() {
        let ask = json!({ "queue": null, "work": { "agent": { "prompt": "Anything new?" } } });
        let mut f = facts(ask, &[], 0, 0);
        assert_eq!(advise(&f).is, Is::Gaps);
        let run = |kind: &str, times: u32| RunRecord {
            kind: kind.into(),
            ok: true,
            times,
            version: 3,
            ..Default::default()
        };
        f.history = vec![run("check", 47), run("work", 1)];
        let a = advise(&f);
        assert_eq!((a.is, a.draft), (Is::Words, None));
        assert!(
            a.basis[0].contains("47 of its last 48 rounds"),
            "{:?}",
            a.basis
        );
        assert!(a.words[0].contains("up to 24 times a day"), "{:?}", a.words);
    }
}
