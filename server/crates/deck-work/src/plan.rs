//! A plan as data from MAIN: checked, and what is ready is started. It is
//! never written, extended or reordered here, and a failed step is told, not
//! mended.

use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};

use crate::task::{is_step, Task};

pub use deck_catalog::Limits;

/// What `task plan FILE` reads and `deck.task.plan` takes.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Plan {
    pub steps: Vec<Step>,
    /// Within those of the task it belongs to.
    pub limits: Limits,
}

/// Each becomes the task `<task>/<id>`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Step {
    /// [`crate::task::is_step`]
    pub id: String,
    pub title: String,
    /// What its worker is told to do.
    pub task: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub role: Option<String>,
    pub after: Vec<String>,
    /// It changes files; without it a step only reads.
    pub writes: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub review: Option<ReviewOf>,
}

/// This step reviews another one.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ReviewOf {
    pub of: String,
    /// Without a valid verdict that step is not done.
    pub required: bool,
}

/// Why a plan is not taken; all of it at once, and nothing of it is started.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Problem {
    pub step: Option<String>,
    pub why: String,
}

/// More than this is no plan any more.
const STEPS: usize = 50;

/// All that is wrong with it. `role`: is there such a one?
pub fn check(plan: &Plan, task: &Task, role: &dyn Fn(&str) -> Result<(), String>) -> Vec<Problem> {
    let mut wrong = Vec::new();
    let mut say = |step: Option<&str>, why: String| {
        wrong.push(Problem {
            step: step.map(Into::into),
            why,
        })
    };
    if plan.steps.is_empty() || plan.steps.len() > STEPS {
        say(None, format!("a plan has 1 to {STEPS} steps"));
    }
    if task.id.matches('/').count() >= crate::desk::DEEP {
        say(None, "steps of steps end here".into());
    }
    let there = |id: &str| plan.steps.iter().find(|s| s.id == id);
    let mut seen = BTreeSet::new();
    for s in &plan.steps {
        let own = Some(&*s.id);
        if !is_step(&s.id) {
            let why = "a step's id is of a-z, 0-9 and -, and not a1, a2 …";
            say(own, why.into());
        } else if !seen.insert(&*s.id) {
            say(own, "there are two of this id".into());
        }
        if s.task.trim().is_empty() {
            say(
                own,
                "`task` is missing: what its worker is told to do".into(),
            );
        }
        if let Some(Err(why)) = s.role.as_deref().map(role) {
            say(own, why);
        }
        for a in &s.after {
            if there(a).is_none() {
                say(own, format!("it comes after {a}, which is no step"));
            }
        }
        let Some(r) = &s.review else { continue };
        if r.of == s.id {
            say(own, "nobody reviews their own work".into());
        } else if there(&r.of).is_none() {
            say(own, format!("it reviews {}, which is no step", r.of));
        }
        if s.writes {
            say(own, "a review changes no files".into());
        }
        let same = |o: &&Step| {
            o.review
                .as_ref()
                .is_some_and(|o| o.required && o.of == r.of)
        };
        if r.required && plan.steps.iter().filter(same).count() > 1 {
            say(
                own,
                format!("one step says whether {} is done, not two", r.of),
            );
        }
    }
    let round = circle(plan);
    if !round.is_empty() {
        say(
            None,
            format!("each waits for another: {}", round.join(", ")),
        );
    }
    let (own, most) = (plan.limits, task.limits);
    for (name, own, most) in [
        (
            "minutes",
            own.minutes.map(u64::from),
            most.minutes.map(u64::from),
        ),
        (
            "attempts",
            own.attempts.map(u64::from),
            most.attempts.map(u64::from),
        ),
        (
            "workers",
            own.workers.map(u64::from),
            most.workers.map(u64::from),
        ),
        ("tokens", own.tokens, most.tokens),
    ] {
        match (own, most) {
            (Some(0), _) => say(None, format!("{name}: 0 is no limit to work with")),
            (Some(own), Some(most)) if own > most => {
                say(
                    None,
                    format!("{name}: the task has {most}, the plan wants {own}"),
                );
            }
            _ => {}
        }
    }
    wrong
}

/// The steps that never come to their turn.
fn circle(plan: &Plan) -> Vec<&str> {
    let mut left: Vec<&Step> = plan.steps.iter().collect();
    loop {
        let waits = |s: &&Step| {
            let after = crate::steps::comes_after(s);
            left.iter().any(|l| after.contains(&&*l.id))
        };
        let next: Vec<&Step> = left.iter().copied().filter(waits).collect();
        if next.len() == left.len() {
            return next.into_iter().map(|s| &*s.id).collect();
        }
        left = next;
    }
}
