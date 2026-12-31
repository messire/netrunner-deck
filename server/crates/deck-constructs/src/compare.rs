//! What a draft would do beside the bot as it is, on the same examples
//! (#229), and the methods of the advice:
//!
//! * `advise {id}`: `advise::Advice`, with `declined` and the last comparison
//!   of that draft; with `{draft, declined}` the user's no to it is kept;
//! * `compare {id, draft?, spec?, examples?}`: only the plan: how many calls,
//!   what is left today, why it cannot be done. `confirm: true` starts it; the
//!   user does that on the bot's card.
//!
//! It works on examples alone. No event, cursor, queue, history or count of
//! what was used is touched, `act` never runs, and a whole Claude Code has
//! only tools that read and stand-ins for its servers (`stand_in`): a bot that
//! needs more is refused, for half a comparison says nothing. Its calls count
//! among those of the day and leave a part of them to the bot.
//! `compare.json` keeps the last one; it goes into no copy.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::advise::{advise, same_server, Advice, Facts, From};
use crate::engine::{
    event_of, internal, invalid, missing, prompt_of, text, whole_of, Answer, AskError, Engine,
    Live, Pass, Refusal, Whole, SKIP,
};
use crate::migrate::Called;
use crate::ran::{Out, Why};
use crate::spec::Spec;
use crate::stand_in::{Answers, READS};
use crate::store::{Event, Trial};
use crate::{ledger, place, runs, said, schedule, store, used};

pub(crate) const FILE: &str = "compare.json";
const EXAMPLES_MAX: usize = 10;
/// Taken from the last trial when nobody names any.
const EXAMPLES_OWN: usize = 3;
const TEXT_MAX: usize = 2000;
const KEPT_MAX: usize = 256 * 1024;
const SIDE_MAX_S: u64 = 900;
/// One of so many calls of the day stays the bot's own.
const KEEPS: u32 = 5;
/// Claude Code's own that do nothing outside a session: neither side has them.
const HARMLESS: [&str; 7] = [
    "TodoWrite",
    "ToolSearch",
    "TaskCreate",
    "TaskGet",
    "TaskList",
    "TaskUpdate",
    "ExitPlanMode",
];
const COMPARED: &str = "This is a comparison of two versions of you on an example. You have only tools that read, and what \
answers for a server is a stand-in. Do the work as far as it goes; where you would write or send something, say in your last \
message exactly what and where.";

// ---- for the host ----

/// One side of a comparison at one example (`Host::compare`).
pub struct Side<'a> {
    pub whole: Whole<'a>,
    pub answers: &'a Answers,
    /// Skills, agents and commands it used or names: none may bring hooks.
    pub names: &'a [String],
    /// Only whether it can be done: nothing is started, nobody is asked.
    pub look: bool,
}

#[derive(Debug, Clone, Default)]
pub struct Did {
    pub text: String,
    /// As `Sign::Cost`.
    pub cost: Value,
    /// Its calls of the stand-ins and of what reads, in their order.
    pub calls: Vec<Called>,
}

// ---- what is kept ----

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Example {
    #[serde(default, skip_serializing_if = "Value::is_null")]
    pub event: Value,
    /// Texts that must stand in what comes out, or `[skip]`: nothing to do.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub expect: Vec<String>,
    /// What each server answers, by tool.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub answers: Answers,
}

/// What one side came to.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Outcome {
    pub text: String,
    /// Where `act` would have written that; it was not run.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub target: Option<String>,
    pub skipped: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    /// What was expected and is not there.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub lacks: Vec<String>,
    /// The same call of a server once more.
    pub double: u32,
    /// Answers of the model, tokens it read and wrote, list price.
    pub calls: u64,
    pub tokens: u64,
    pub usd: f64,
    pub ms: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Verdict {
    Same,
    Better,
    /// Another answer, and nothing says which is right.
    Other,
    Worse,
    /// Neither side did what it had to: that says nothing for the draft.
    Neither,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Line {
    pub key: String,
    pub verdict: Verdict,
    /// The example said what is expected.
    pub judged: bool,
    /// The bot as it is found work here, and the draft did not.
    pub missed: bool,
    pub from: Outcome,
    pub to: Outcome,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Sum {
    pub calls: u64,
    pub tokens: u64,
    pub usd: f64,
    pub ms: u64,
    pub double: u32,
    pub failed: u32,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Report {
    /// `Advice::id`, or that of a spec somebody named.
    pub draft: String,
    /// The version it was compared with.
    pub version: u32,
    /// running, done or failed.
    pub state: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    pub at_ms: u64,
    pub of: usize,
    pub lines: Vec<Line>,
    pub same: u32,
    pub better: u32,
    pub other: u32,
    pub worse: u32,
    pub neither: u32,
    pub missed: u32,
    pub unjudged: u32,
    pub from: Sum,
    pub to: Sum,
    /// Nothing got worse. It is applied by nobody but the user all the same.
    pub may_apply: bool,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct State {
    pub last: Option<Report>,
    /// The advice the user said no to.
    pub declined: Option<String>,
}

impl State {
    /// The node may have gone down in the middle.
    pub fn found(&mut self) {
        for r in self.last.iter_mut().filter(|r| r.state == "running") {
            r.state = "failed".into();
            r.reason = Some("the node went down during the comparison".into());
        }
    }
}

pub(crate) fn summary(live: &Live) -> Value {
    match &live.compare.last {
        Some(r) if r.state == "running" => json!({ "comparing": r.lines.len() }),
        _ => json!({}),
    }
}

// ---- the plan ----

#[derive(Debug, Clone, Serialize)]
pub struct Plan {
    pub draft: String,
    pub version: u32,
    pub examples: Vec<Example>,
    /// Calls that count, at most; a whole Claude Code answers several times in one.
    pub calls: u32,
    pub used: u32,
    pub per_day: u32,
    /// So many of them stay the bot's own.
    pub keeps: u32,
    pub can: bool,
    /// Why it cannot be done.
    pub why: Vec<String>,
    pub unjudged: usize,
    /// The servers each example has to answer for.
    pub servers: Vec<String>,
    /// A whole Claude Code: its context and what it reads is real, the rest not.
    pub whole: bool,
}

/// The servers of a bot, by the names their tools go by.
fn servers(specs: [&Spec; 2], u: &used::State) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut add = |name: &str| {
        if !out.iter().any(|had| same_server(had, name)) {
            out.push(name.into());
        }
    };
    let agents = specs.iter().filter_map(|s| s.work.agent.as_ref());
    for a in agents.clone() {
        a.connectors.iter().for_each(|c| add(c));
    }
    let needs = agents
        .filter_map(|a| a.harness.as_ref())
        .flat_map(|h| &h.needs);
    let all = needs.chain(u.names.keys()).chain(&u.named);
    all.filter_map(|n| n.strip_prefix("mcp/")).for_each(add);
    out
}

/// The Skills, agents and commands of both sides.
fn files(specs: [&Spec; 2], u: &used::State) -> Vec<String> {
    let agents = specs.iter().filter_map(|s| s.work.agent.as_ref());
    let needs = agents
        .filter_map(|a| a.harness.as_ref())
        .flat_map(|h| &h.needs);
    let all: BTreeSet<&String> = needs.chain(u.names.keys()).chain(&u.named).collect();
    let of = |n: &&String| n.contains('/') && !n.starts_with("mcp/");
    all.into_iter().filter(of).cloned().collect()
}

/// Why a whole Claude Code cannot be compared without its hands.
fn hands(specs: [&Spec; 2], u: &used::State, examples: &[Example]) -> Vec<String> {
    let mut out = Vec::new();
    if u.runs == 0 {
        out.push("nobody knows yet which tools it uses: no session of this version is over".into());
    }
    let own = specs
        .iter()
        .filter_map(|s| s.work.agent.as_ref()?.harness.as_ref());
    let named = own.filter_map(|h| h.tools.as_ref()).flatten();
    // (A subagent is noted by its own name, and starts by the tool Agent.)
    let tool = |n: &String| match n.split_once('/') {
        None => Some(n.clone()),
        Some(("agent", _)) => Some("Agent".into()),
        Some(_) => None,
    };
    let tools: BTreeSet<String> = (u.names.keys().chain(&u.named).filter_map(tool))
        .chain(named.cloned())
        .filter(|t| !READS.contains(&t.as_str()) && !HARMLESS.contains(&t.as_str()))
        .collect();
    if !tools.is_empty() {
        let tools: Vec<String> = tools.into_iter().collect();
        out.push(format!(
            "it works with {}: that could change something outside, and without it the comparison would say nothing",
            tools.join(", ")
        ));
    }
    for (i, e) in examples.iter().enumerate() {
        let lacks: Vec<String> = servers(specs, u)
            .into_iter()
            .filter(|s| {
                let has = |(name, all): (&String, &serde_json::Map<String, Value>)| {
                    same_server(name, s) && !all.is_empty()
                };
                !e.answers.iter().any(has)
            })
            .collect();
        if !lacks.is_empty() {
            out.push(format!(
                "example {} has no answers of {}: the real one is never asked",
                i + 1,
                lacks.join(", ")
            ));
        }
    }
    out
}

/// What a comparison of these two could not show, or must not try.
fn beyond(from: &Spec, to: &Spec) -> Vec<String> {
    let mut out = Vec::new();
    let (Some(a), Some(b)) = (&from.work.agent, &to.work.agent) else {
        return vec!["there is no step of the model in it to compare".into()];
    };
    if a.workspace != b.workspace {
        out.push("the draft works in another folder, or in another way".into());
    }
    if a.first.is_some() || b.first.is_some() {
        out.push("a first stage (`work.agent.first`) is not compared yet".into());
    }
    let mut like = to.clone();
    (like.work.agent, like.contract) = (from.work.agent.clone(), from.contract);
    if like != *from {
        out.push("more than the step of the model differs: only that is compared".into());
    }
    out
}

/// The examples of its last trial, or one round without an event.
fn own_examples(spec: &Spec, trial: &Trial) -> Vec<Example> {
    let of_trial = trial.events.iter().take(EXAMPLES_OWN).map(|e| Example {
        event: e.clone(),
        ..Default::default()
    });
    let all: Vec<Example> = of_trial.collect();
    if all.is_empty() && spec.work.check.is_none() && spec.queue.is_none() {
        return vec![Example::default()];
    }
    all
}

struct Pair {
    draft: String,
    from: From,
    specs: [Spec; 2],
    used: used::State,
}

fn plan(engine: &Engine, id: &str, params: &Value) -> Result<(Plan, Pair), Refusal> {
    let advice = advice(engine, id)?;
    let named = params.get("spec").filter(|s| !s.is_null());
    let (draft, to) = match named {
        Some(s) => {
            let spec = Spec::parse(s.clone()).map_err(invalid)?;
            let of = json!([advice.from.version, spec]).to_string();
            (crate::digest(of.as_bytes())[..12].to_string(), spec)
        }
        None => match advice.draft {
            Some(d) => (advice.id, d),
            None => return Err(("no_draft", "there is no draft to compare it with".into())),
        },
    };
    if let Some(read) = params.get("draft").and_then(Value::as_str) {
        if read != draft {
            return Err((
                "conflict",
                "the bot or the advice changed meanwhile: read it again".into(),
            ));
        }
    }
    let day = schedule::day_of(engine.host.now_ms());
    let (from, trial, used, calls_today, revision) = engine.read_live(id, |l| {
        let s = &l.bot.state;
        let calls = if s.ai_day == day { s.ai_used } else { 0 };
        (
            l.bot.spec.clone(),
            s.trial.clone(),
            l.used.clone(),
            calls,
            l.bot.meta.revision,
        )
    })?;
    let examples: Vec<Example> = match params.get("examples").filter(|e| !e.is_null()) {
        Some(e) => serde_json::from_value(e.clone()).map_err(|e| {
            invalid(format!(
                "examples: a list of {{event, expect, answers}}: {e}"
            ))
        })?,
        None => own_examples(&from, &trial),
    };
    let used = if used.version == advice.from.version {
        used
    } else {
        used::State::default()
    };
    let specs = [from, to];
    let both = [&specs[0], &specs[1]];
    let whole = specs[0].whole().is_some();
    let mut why = beyond(&specs[0], &specs[1]);
    if examples.is_empty() {
        why.push("there is no example yet: give an event it could get".into());
    }
    if examples.len() > EXAMPLES_MAX {
        why.push(format!("at most {EXAMPLES_MAX} examples at once"));
    }
    if whole {
        why.extend(hands(both, &used, &examples));
    }
    let per_day = specs[0].limits.ai_per_day;
    let calls = 2 * examples.len() as u32;
    let keeps = per_day.div_ceil(KEEPS);
    if calls_today + calls + keeps > per_day {
        why.push(format!(
            "it takes {calls} calls; of today's {per_day} are {calls_today} used, and {keeps} stay the bot's own"
        ));
    }
    if let Err(AskError::Later { reason, .. } | AskError::Failed(reason)) = engine.host.may_ask() {
        why.push(reason);
    }
    let pair = Pair {
        draft: draft.clone(),
        from: From {
            version: advice.from.version,
            revision,
        },
        specs,
        used,
    };
    if whole && why.is_empty() {
        // The host knows what the files of its Skills bring along.
        for i in 0..2 {
            let looked = side(engine, id, &pair, i, &examples[0], true);
            if let Err(AskError::Later { reason, .. } | AskError::Failed(reason)) = looked {
                why.push(reason);
            }
        }
        why.dedup();
    }
    let plan = Plan {
        draft,
        version: pair.from.version,
        unjudged: examples.iter().filter(|e| e.expect.is_empty()).count(),
        servers: if whole {
            servers([&pair.specs[0], &pair.specs[1]], &pair.used)
        } else {
            Vec::new()
        },
        examples,
        calls,
        used: calls_today,
        per_day,
        keeps,
        can: why.is_empty(),
        why,
        whole,
    };
    Ok((plan, pair))
}

// ---- the comparison ----

/// A run of its own kind: the bot does not know it, and its node books what it
/// costs as a trial's.
fn pass(engine: &Engine, id: &str, spec: &Spec, version: u32) -> Result<Pass, String> {
    let down = engine.going_down().clone();
    let p = engine.read(id, |b| engine.pass_of(b, spec.clone(), version, down));
    let mut p = p.map_err(|(_, why)| why)?;
    p.trial = true;
    p.fare.is_for(Some(Why::Service), false);
    Ok(p)
}

fn example_event(e: &Example, now: u64) -> Result<Event, String> {
    let time = json!({ "key": "trial" });
    event_of(if e.event.is_null() { &time } else { &e.event }, now)
}

/// Side `i` of the pair at one example.
fn side(
    engine: &Engine,
    id: &str,
    pair: &Pair,
    i: usize,
    example: &Example,
    look: bool,
) -> Result<Outcome, AskError> {
    let failed = AskError::Failed;
    let spec = &pair.specs[i];
    let now = engine.host.now_ms();
    let p = pass(engine, id, spec, pair.from.version).map_err(failed)?;
    let mut e = example_event(example, now).map_err(failed)?;
    let mut out = Outcome::default();
    let (words, cost, calls) = if spec.whole().is_some() {
        let mut whole = whole_of(&p, &|_| {}).expect("it is a whole one");
        let prompt = if example.event.is_null() {
            whole.prompt.to_string()
        } else {
            prompt_of(whole.prompt, &e, &runs::random())
        };
        whole.prompt = &prompt;
        whole.within = whole.within.min(Duration::from_secs(SIDE_MAX_S));
        let told = [place::purpose(spec), Some(COMPARED.into())];
        whole.told = Some(told.into_iter().flatten().collect::<Vec<_>>().join("\n\n"));
        let names = files([&pair.specs[0], &pair.specs[1]], &pair.used);
        let side = Side {
            whole,
            answers: &example.answers,
            names: &names,
            look,
        };
        if look {
            return engine.host.compare(&side, &p.stop).map(|_| out);
        }
        let day = takes(engine, &p)?;
        p.fare.asks();
        let did = engine.host.compare(&side, &p.stop);
        if matches!(did, Err(AskError::Later { .. })) {
            let _ = engine.with(id, |l| l.bot.state.not_called(&day));
            p.fare.not_asked();
        }
        match did {
            Ok(d) => (Ok(d.text), d.cost, d.calls),
            Err(e) => (Err(e), Value::Null, Vec::new()),
        }
    } else {
        let agent = spec.work.agent.as_ref().expect("a step to compare");
        let own = &spec.permissions.actions;
        let target = e.target.clone();
        e.target = target.or_else(|| (own.len() == 1).then(|| own[0].target.clone()));
        keeps(engine, &p)?;
        match engine.think(&p, &agent.prompt, agent.model.as_deref(), &e, "") {
            Ok((text, cost)) => (Ok(text), cost, Vec::new()),
            Err(e) => (Err(e), Value::Null, Vec::new()),
        }
    };
    // (Told as a trial is; the bot's own notes hear nothing of it.)
    let going = p.fare.goes(&p.who, now).asked;
    if going {
        p.fare.ends(if words.is_ok() {
            Out::Said
        } else {
            Out::Failed
        });
        let ran = p.fare.over(&p.who, p.at_ms, engine.host.now_ms());
        ran.into_iter().for_each(|r| engine.host.ran(r));
    }
    out.ms = engine.host.now_ms().saturating_sub(now);
    let n = |k: &str| cost[k].as_u64().unwrap_or(0);
    out.calls = n("turns").max(u64::from(going));
    out.tokens = n("in") + n("out") + n("cache_read") + n("cache_write");
    out.usd = cost["usd"].as_f64().unwrap_or(0.0);
    let mut seen = BTreeSet::new();
    let asked = calls.iter().filter(|c| c.tool.starts_with("mcp__"));
    out.double = asked.filter(|c| !seen.insert((&c.tool, &c.input))).count() as u32;
    match words {
        // A limit, or the node goes down: that says nothing of either side.
        Err(e @ AskError::Later { .. }) => return Err(e),
        Err(e) if p.stop.load(Ordering::Relaxed) => return Err(e),
        Err(AskError::Failed(why)) => out.error = Some(why),
        Ok(text) => {
            let secrets = engine.known_secrets();
            let said = said::taken(&text, &secrets);
            out.skipped = text.trim() == SKIP || said.end == said::End::Skip;
            if let said::End::Failed(why) = said.end {
                out.error = Some(why);
            }
            e.result = Some(text.clone());
            out.text = said.text;
            if spec.work.act.is_some() && !out.skipped {
                let given = engine.input(&p, &e);
                let target = given["event"]["target"].as_str().unwrap_or("");
                out.target = Some(target.into());
                if !spec.may_write(target) {
                    out.skipped = true;
                }
            }
        }
    }
    let heard = out.text.to_lowercase();
    let lacks = |x: &&String| match x.trim() {
        SKIP => !out.skipped,
        x => out.skipped || !heard.contains(&x.to_lowercase()),
    };
    out.lacks = example.expect.iter().filter(lacks).cloned().collect();
    if out.error.is_some() {
        out.lacks = example.expect.clone();
    }
    Ok(out)
}

/// Would one more call take what stays the bot's own?
fn keeps(engine: &Engine, p: &Pass) -> Result<(), AskError> {
    let max = p.spec.limits.ai_per_day;
    let day = schedule::day_of(engine.host.now_ms());
    let used = engine.read(&p.who.bot, |b| {
        (b.state.ai_day == day).then_some(b.state.ai_used)
    });
    let used = used.map_err(|(_, why)| AskError::Failed(why))?;
    if used.unwrap_or(0) + max.div_ceil(KEEPS) >= max {
        return Err(AskError::Later {
            reason: "the calls that are left today stay the bot's own".into(),
            until_ms: None,
        });
    }
    Ok(())
}

fn takes(engine: &Engine, p: &Pass) -> Result<String, AskError> {
    keeps(engine, p)?;
    engine.count(p)
}

/// Pure. One example of both sides.
fn judge(key: String, expects: bool, from: Outcome, to: Outcome) -> Line {
    let words = |o: &Outcome| {
        let text = o.text.split_whitespace().collect::<Vec<_>>().join(" ");
        (o.skipped, text.to_lowercase(), o.target.clone())
    };
    let fits = |o: &Outcome| o.lacks.is_empty() && o.error.is_none();
    let missed = to.skipped && !from.skipped && from.error.is_none() && !(expects && fits(&to));
    let verdict = if !fits(&to) && !fits(&from) {
        Verdict::Neither
    } else if !fits(&to) || missed || to.double > from.double {
        Verdict::Worse
    } else if !fits(&from) {
        Verdict::Better
    } else if expects || words(&from) == words(&to) {
        Verdict::Same
    } else {
        Verdict::Other
    };
    Line {
        key,
        verdict,
        judged: expects,
        missed,
        from,
        to,
    }
}

impl Report {
    fn sum(&mut self) {
        let of = |v: Verdict| self.lines.iter().filter(|l| l.verdict == v).count() as u32;
        (self.same, self.better) = (of(Verdict::Same), of(Verdict::Better));
        (self.other, self.worse) = (of(Verdict::Other), of(Verdict::Worse));
        self.neither = of(Verdict::Neither);
        self.missed = self.lines.iter().filter(|l| l.missed).count() as u32;
        self.unjudged = self.lines.iter().filter(|l| !l.judged).count() as u32;
        let all = |side: fn(&Line) -> &Outcome| {
            self.lines
                .iter()
                .map(side)
                .fold(Sum::default(), |s, o| Sum {
                    calls: s.calls + o.calls,
                    tokens: s.tokens + o.tokens,
                    usd: s.usd + o.usd,
                    ms: s.ms + o.ms,
                    double: s.double + o.double,
                    failed: s.failed + u32::from(o.error.is_some()),
                })
        };
        (self.from, self.to) = (all(|l| &l.from), all(|l| &l.to));
        self.may_apply =
            self.state == "done" && self.lines.len() == self.of && self.worse + self.neither == 0;
    }

    /// As it is kept: without secrets, and never large.
    fn kept(mut self, secrets: &[(String, String)]) -> Report {
        let mut max = TEXT_MAX;
        loop {
            for l in &mut self.lines {
                l.key = l.key.chars().take(200).collect();
                for o in [&mut l.from, &mut l.to] {
                    // Cut first: what is taken out after that is whole.
                    for t in [Some(&mut o.text), o.error.as_mut()].into_iter().flatten() {
                        *t = ledger::clean(t, secrets).chars().take(max).collect();
                    }
                    for t in &mut o.lacks {
                        *t = ledger::clean(t, secrets)
                            .chars()
                            .take(max.min(300))
                            .collect();
                    }
                }
            }
            if max < 50 || json!(self).to_string().len() <= KEPT_MAX {
                return self;
            }
            max /= 2;
        }
    }
}

/// Both sides at every example, one after the other. An error: it broke off.
fn run(engine: &Engine, id: &str, pair: &Pair, examples: &[Example]) -> Result<Vec<Line>, String> {
    let why = |e: AskError| match e {
        AskError::Later { reason, .. } | AskError::Failed(reason) => reason,
    };
    let mut lines = Vec::new();
    for e in examples {
        let from = side(engine, id, pair, 0, e, false).map_err(why)?;
        let to = side(engine, id, pair, 1, e, false).map_err(why)?;
        let key = example_event(e, 0).map(|e| e.key).unwrap_or_default();
        lines.push(judge(key, !e.expect.is_empty(), from, to));
        let secrets = engine.known_secrets();
        engine.with(id, |l| {
            if let Some(r) = &mut l.compare.last {
                r.lines = lines.clone();
                *r = std::mem::take(r).kept(&secrets);
            }
        })?;
    }
    Ok(lines)
}

fn begin(engine: &Arc<Engine>, id: &str, plan: &Plan, pair: Pair) -> Result<(), Refusal> {
    let now = engine.host.now_ms();
    if engine.rests() || engine.goes_down() {
        return Err((
            "busy",
            "the server is being updated: try again in a moment".into(),
        ));
    }
    {
        let mut bots = engine.lock();
        let live = bots.get_mut(id).ok_or_else(|| missing(id))?;
        crate::life::may_change(live, "compare", now)?;
        if live
            .compare
            .last
            .as_ref()
            .is_some_and(|r| r.state == "running")
        {
            return Err(("busy", "a comparison of this bot goes on".into()));
        }
        if live.bot.meta.version != pair.from.version {
            return Err((
                "conflict",
                "the bot changed meanwhile: read it again".into(),
            ));
        }
        live.compare.last = Some(Report {
            draft: pair.draft.clone(),
            version: pair.from.version,
            state: "running".into(),
            at_ms: now,
            of: plan.examples.len(),
            ..Default::default()
        });
        if let Err(why) = live.compare.save() {
            // Nobody works on it: the next one may.
            live.compare.last = None;
            return Err(internal(why));
        }
    }
    engine.touched();
    let (engine, id, examples) = (engine.clone(), id.to_string(), plan.examples.clone());
    std::thread::spawn(move || {
        let done = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            run(&engine, &id, &pair, &examples)
        }));
        let done = done.unwrap_or_else(|_| Err("the node hit an error of its own".into()));
        let secrets = engine.known_secrets();
        let _ = engine.with(&id, |l| {
            let Some(mut r) = l.compare.last.take() else {
                return;
            };
            match done {
                Ok(lines) => (r.lines, r.state) = (lines, "done".into()),
                Err(why) => {
                    r.reason = Some(ledger::clean(&why, &secrets));
                    r.state = "failed".into();
                }
            }
            r.sum();
            l.compare.last = Some(r.kept(&secrets));
        });
    });
    Ok(())
}

// ---- the methods ----

/// Anybody may read the advice and a plan. To start a comparison (it costs
/// calls of the day) and to say no to the advice is the user's.
pub fn users_word(method: &str, params: &Value) -> bool {
    let word = match method {
        "advise" => "declined",
        "compare" => "confirm",
        _ => return false,
    };
    !params[word].is_null()
}

fn advice(engine: &Engine, id: &str) -> Result<Advice, Refusal> {
    let mut facts = engine.read_live(id, |l| Facts {
        spec: l.bot.spec.clone(),
        version: l.bot.meta.version,
        revision: l.bot.meta.revision,
        before: store::as_before(&l.bot.dir, Some(l.bot.meta.version)),
        used: l.used.clone(),
        history: l.bot.history.iter().cloned().collect(),
        instructions: Vec::new(),
        beyond: Vec::new(),
        now_ms: engine.host.now_ms(),
    })?;
    if let Some((_, folder)) = facts.spec.whole() {
        let found = crate::rules::found(std::path::Path::new(folder));
        (facts.instructions, facts.beyond) = (found.inside, found.outside);
    }
    Ok(advise(&facts))
}

fn advised(engine: &Engine, params: &Value) -> Answer {
    let id = text(params, "id")?;
    let a = advice(engine, id)?;
    if let Some(no) = params.get("declined").and_then(Value::as_bool) {
        if text(params, "draft")? != a.id {
            return Err((
                "conflict",
                "the advice is another one by now: read it again".into(),
            ));
        }
        let kept = no.then(|| a.id.clone());
        engine
            .with(id, |l| l.compare.declined = kept)
            .map_err(internal)?;
    }
    let (declined, last) = engine.read_live(id, |l| {
        let c = &l.compare;
        let its = |r: &&Report| r.draft == a.id && r.version == a.from.version;
        (
            c.declined.as_ref() == Some(&a.id),
            c.last.as_ref().filter(its).cloned(),
        )
    })?;
    let mut out = json!(a);
    (out["declined"], out["comparison"]) = (json!(declined), json!(last));
    Ok(out)
}

fn compared(engine: &Arc<Engine>, params: &Value) -> Answer {
    let id = text(params, "id")?;
    let (plan, pair) = plan(engine, id, params)?;
    let draft = plan.draft.clone();
    if params.get("confirm").and_then(Value::as_bool) == Some(true) {
        if !plan.can {
            return Err(("cannot_compare", plan.why.join("; ")));
        }
        begin(engine, id, &plan, pair)?;
    }
    let last = engine.read_live(id, |l| l.compare.last.clone())?;
    Ok(json!({ "plan": plan, "comparison": last.filter(|r| r.draft == draft) }))
}

pub(crate) fn call(engine: &Arc<Engine>, method: &str, params: &Value) -> Option<Answer> {
    if !matches!(method, "advise" | "compare") {
        return None;
    }
    if let Ok(id) = text(params, "id") {
        if crate::life::holds(engine, id) {
            return Some(Err(crate::life::refusal(engine, id)));
        }
    }
    Some(match method {
        "advise" => advised(engine, params),
        _ => compared(engine, params),
    })
}
