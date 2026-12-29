//! The steps of a plan, and what a task may spend. The server starts what is
//! ready, stops what has spent its part, and tells whoever made the plan, also
//! of what stands still; it never writes, extends or mends one.

use std::collections::{BTreeMap, HashMap};

use deck_constructs::ledger::Record;
use deck_constructs::turn::At;

use crate::desk::{By, Desk, Refused};
use crate::plan::{check, Plan, Problem, Step};
use crate::review::required;
use crate::task::{Limits, On, StoreError, Task, Wait};
use crate::wait::{works, Node};

/// No output and no moving process for so long: its owner is told. It is not
/// ended: what it waits for may be on another machine.
pub const STALL_MS: u64 = 15 * 60_000;
/// So much a call counts for while nobody knows its tokens.
pub const CALL_TOKENS: u64 = 20_000;

/// Something the owner of a step has to look at.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Told {
    pub step: String,
    /// The pane of whoever works on the task above.
    pub to: String,
    /// The same change has the same one, however often it is told.
    pub event: String,
    pub what: String,
}

fn child(task: &Task, step: &str) -> String {
    format!("{}/{step}", task.id)
}

/// The step of its parent's plan that this task is.
pub fn step_of<'a>(all: &'a BTreeMap<&str, &Task>, t: &Task) -> Option<&'a Step> {
    let up = all.get(t.parent.as_deref()?)?;
    let own = t.id.rsplit_once('/')?.1;
    up.plan.as_ref()?.steps.iter().find(|s| s.id == own)
}

fn worked(t: &Task, now: u64) -> u64 {
    let live = t.attempt.as_ref().filter(|a| a.ended_ms.is_none());
    t.worked_ms + live.map_or(0, |a| now.saturating_sub(a.since_ms))
}

/// What is used up of `limits` by all of these together.
fn used_up(limits: &Limits, of: &[&Task], node: &dyn Node, now: u64) -> Option<String> {
    let minutes = of.iter().map(|t| worked(t, now)).sum::<u64>() / 60_000;
    if let Some(most) = limits.minutes.filter(|m| minutes >= u64::from(*m)) {
        return Some(format!("all of its {most} minutes of work are used"));
    }
    let most = limits.tokens?;
    let spent: u64 = of.iter().map(|t| node.spent(t)).sum();
    (spent >= most).then(|| format!("all of its {most} tokens are used"))
}

impl Desk<'_> {
    /// Takes a plan, whole or not at all. `role`: is there such a one? Again
    /// with other steps: what has begun stays as it is, and what is held for
    /// a limit goes on within the new ones.
    pub fn plan(
        &self,
        id: &str,
        rev: u64,
        mut plan: Plan,
        by: &By,
        role: &dyn Fn(&str) -> Result<(), String>,
    ) -> Result<Task, Refused> {
        let mut task = self.mine(id, by, "a plan")?;
        crate::desk::same_rev(&task, Some(rev))?;
        for s in &mut plan.steps {
            (s.title, s.task) = (self.clean(&s.title), self.clean(&s.task));
        }
        let mut wrong = check(&plan, &task, role);
        let mut say = |step: &str, why: &str| {
            wrong.push(Problem {
                step: Some(step.into()),
                why: why.into(),
            })
        };
        for s in &plan.steps {
            match self.tasks.get(&child(&task, &s.id)) {
                Ok(t) if t.attempt.is_some() || t.at.over() => {
                    if !self.is_step(&t, s) {
                        say(&s.id, "it has begun already: give the new one another id");
                    }
                }
                Ok(_) | Err(StoreError::Missing) => {}
                Err(e) => return Err(crate::desk::refused(e)),
            }
        }
        for s in task.plan.iter().flat_map(|p| &p.steps) {
            let open = || {
                let there = self.tasks.get(&child(&task, &s.id));
                there.is_ok_and(|t| !t.at.over())
            };
            if !plan.steps.iter().any(|n| n.id == s.id) && open() {
                say(&s.id, "it is open and not in the new plan: cancel it first");
            }
        }
        let folder = std::path::Path::new(task.worktree.as_ref().unwrap_or(&task.cwd));
        if plan.steps.iter().any(|s| s.review.is_some())
            && crate::brief::git(folder, &["rev-parse", "--show-toplevel"]).is_none()
        {
            wrong.push(Problem {
                step: None,
                why: "a review names the state of a git repository, and the folder is in none"
                    .into(),
            });
        }
        if !wrong.is_empty() {
            let line = |p: Problem| match p.step {
                Some(s) => format!("{s}: {}", p.why),
                None => p.why,
            };
            let all: Vec<String> = wrong.into_iter().map(line).collect();
            return Err(("invalid_params", all.join("\n")));
        }
        for s in &plan.steps {
            let id = child(&task, &s.id);
            if !task.children.contains(&id) {
                task.children.push(id);
            }
        }
        task.plan = Some(plan);
        // The plan first: what a crash leaves out is put there by `grow`.
        let task = self.put(&task)?;
        self.grow(&task)?;
        for id in &task.children {
            let Ok(mut t) = self.tasks.get(id) else {
                continue;
            };
            if t.at == At::Held && t.wait.as_ref().is_some_and(|w| w.on == On::Limit) {
                self.again(&mut t)?;
                self.put(&t)?;
            }
        }
        Ok(task)
    }

    /// As [`Desk::goes_on`], but not before the steps it comes after.
    pub(crate) fn again(&self, t: &mut Task) -> Result<(), Refused> {
        self.goes_on(t);
        let step = self.in_plan(t)?.map(|(_, s)| s);
        if let Some(s) = step.filter(|s| !comes_after(s).is_empty()) {
            t.wait = Some(on_steps(&s, &[]));
        }
        Ok(())
    }

    fn is_step(&self, t: &Task, s: &Step) -> bool {
        t.goal == self.clean(&s.task) && t.role == s.role
    }

    /// The tasks of the plan's steps, as far as they are not there.
    pub(crate) fn grow(&self, task: &Task) -> Result<(), Refused> {
        let Some(plan) = &task.plan else {
            return Ok(());
        };
        for s in &plan.steps {
            let id = child(task, &s.id);
            let had = match self.tasks.get(&id) {
                Ok(t) if t.attempt.is_some() || t.at.over() || self.is_step(&t, s) => continue,
                Ok(t) => t,
                Err(StoreError::Missing) => Task {
                    id,
                    created_ms: self.now,
                    moved_ms: self.now,
                    ..Default::default()
                },
                Err(e) => return Err(crate::desk::refused(e)),
            };
            let title = if s.title.is_empty() {
                &s.task
            } else {
                &s.title
            };
            let attempts = Limits {
                attempts: plan.limits.attempts,
                ..Default::default()
            };
            let above = Limits {
                attempts: task.limits.attempts,
                ..Default::default()
            };
            let mut step = Task {
                title: deck_constructs::ledger::short(&self.clean(title), 200),
                goal: self.clean(&s.task),
                role: s.role.clone(),
                // The rest is counted for the plan as a whole.
                limits: attempts.within(above),
                class: task.class,
                policy_digest: task.policy_digest.clone(),
                cwd: task.cwd.clone(),
                worktree: task.worktree.clone(),
                parent: Some(task.id.clone()),
                priority: task.priority,
                ..had
            };
            if !comes_after(s).is_empty() {
                step.wait = Some(on_steps(s, &[]));
            }
            self.put(&step)?;
        }
        Ok(())
    }

    /// What the plans and limits ask for now: steps whose turn has come are
    /// free to begin, and what has spent its part is held. `ended`: whose programs are to be ended.
    pub(crate) fn steps(&self, node: &dyn Node, ended: &mut Vec<Task>) -> Result<(), Refused> {
        let all = self.tasks.all().map_err(crate::desk::refused)?;
        for t in all.iter().filter(|t| !t.at.over()) {
            self.grow(t)?;
        }
        let all = self.tasks.all().map_err(crate::desk::refused)?;
        let by_id: BTreeMap<&str, &Task> = all.iter().map(|t| (&*t.id, t)).collect();
        let mut stop: HashMap<&str, String> = HashMap::new();
        for t in all.iter().filter(|t| !t.at.over()) {
            let below = format!("{}/", t.id);
            let below: Vec<&Task> = all.iter().filter(|c| c.id.starts_with(&below)).collect();
            // A chat that was there before its task is the user's, idle or not.
            let own = t.attempt.as_ref().is_none_or(|a| !a.unmarked).then_some(t);
            let with: Vec<&Task> = below.iter().copied().chain(own).collect();
            let whole = used_up(&t.limits, &with, node, self.now);
            let plan = t.plan.as_ref();
            let part = plan.and_then(|p| used_up(&p.limits, &below, node, self.now));
            if let Some(what) = whole {
                for c in with {
                    stop.insert(&c.id, what.clone());
                }
            } else if let Some(what) = part {
                for c in &below {
                    stop.insert(&c.id, what.clone());
                }
            }
        }
        for t in all.iter().filter(|t| !t.at.over()) {
            let mut new = t.clone();
            let up = t.parent.as_deref().and_then(|p| by_id.get(p));
            if t.wait.as_ref().is_some_and(|w| w.on == On::Review) {
                let by = up.and_then(|up| by_id.get(&*child(up, &required(up, t)?.id)));
                if by.is_none_or(|by| by.at == At::Cancelled) {
                    let what = "its reviewer was given up: say whether it is done";
                    self.held(&mut new, On::User, what.into());
                    self.put(&new)?;
                    continue;
                }
            }
            if let Some(what) = stop.remove(&*t.id) {
                // Held for something else already, it begins nothing either.
                let reviewed = t.wait.as_ref().is_some_and(|w| w.on == On::Review);
                if matches!(t.at, At::Held | At::Failed) || reviewed {
                    continue;
                }
                let ran = works(t);
                self.ends(&mut new);
                self.held(&mut new, On::Limit, what);
                let new = self.put(&new)?;
                if ran {
                    ended.push(new);
                }
                continue;
            }
            let waits = t.wait.as_ref().is_some_and(|w| w.on == On::Steps);
            let Some(step) = step_of(&by_id, t).filter(|_| waits) else {
                continue;
            };
            let up = up.expect("it has a step");
            let open: Vec<(&str, At)> = comes_after(step)
                .into_iter()
                .filter_map(|id| match by_id.get(&*child(up, id)) {
                    Some(t) if t.at == At::Done => None,
                    // Its author is through, and it waits for this step's word.
                    Some(t) if is_asked(step, t) => None,
                    t => Some((id, t.map_or(At::Queued, |t| t.at))),
                })
                .collect();
            let wait = on_steps(step, &open);
            if open.is_empty() {
                self.goes_on(&mut new);
            } else if t.wait.as_ref() != Some(&wait) {
                new.wait = Some(wait);
            } else {
                continue;
            }
            self.put(&new)?;
        }
        Ok(())
    }

    /// What the owners of steps were not told yet. After it was sent:
    /// [`Desk::was_told`].
    pub fn to_tell(&self, node: &dyn Node) -> Result<Vec<Told>, Refused> {
        let Some(ledger) = self.ledger else {
            return Ok(Vec::new());
        };
        let all = self.tasks.all().map_err(crate::desk::refused)?;
        let pane = |t: &Task| {
            let up = all.iter().find(|u| Some(&u.id) == t.parent.as_ref())?;
            up.attempt
                .as_ref()
                .filter(|_| works(up))
                .map(|a| a.pane.clone())
        };
        let told = all.iter().filter(|t| matches!(t.at, At::Held | At::Failed));
        let told = told.filter_map(|t| {
            // One that is looked at again and again is told once.
            let n = t.attempt.as_ref().map_or(0, |a| a.n);
            let on = serde_json::json!(t.wait.as_ref().map(|w| w.on));
            let on = on.as_str().unwrap_or("");
            let event = format!("{}/told/a{n}/{}/{on}", t.id, t.at.word());
            let why = t.wait.as_ref().map_or("", |w| &w.what);
            Some(Told {
                step: t.id.clone(),
                to: pane(t)?,
                what: format!("{} is {}: {why}", t.title, t.at.word()),
                event,
            })
        });
        let quiet = all.iter().filter(|t| t.at == At::Running && works(t));
        let quiet = quiet.filter_map(|t| {
            let to = pane(t)?;
            // Whoever waits for steps of its own is quiet, and a chat is the user's.
            let below = format!("{}/", t.id);
            let mut below = all.iter().filter(|c| c.id.starts_with(&below));
            let a = t.attempt.as_ref().filter(|a| !a.unmarked)?;
            if !below.all(|c| c.at.over()) {
                return None;
            }
            let min = node.quiet_ms(t).filter(|q| *q >= STALL_MS)? / 60_000;
            Some(Told {
                step: t.id.clone(),
                to,
                event: format!("{}/told/a{}/quiet", t.id, a.n),
                what: format!(
                    "for {min} min nothing was printed and no process of it moved. It goes on"
                ),
            })
        });
        // And once when a plan is through: the rest is its owner's.
        let through = all.iter().filter(|t| t.plan.is_some() && works(t));
        let through = through.filter_map(|t| {
            let steps = || all.iter().filter(|c| c.parent.as_ref() == Some(&t.id));
            let last = steps().map(|c| c.moved_ms).max()?;
            steps().all(|c| c.at.over()).then(|| Told {
                step: t.id.clone(),
                to: t.attempt.as_ref().map_or(String::new(), |a| a.pane.clone()),
                event: format!("{}/told/{last}/through", t.id),
                what: "all its steps are over".into(),
            })
        });
        let told = told.chain(quiet).chain(through);
        Ok(told.filter(|t| !ledger.has(&t.event)).collect())
    }

    pub fn was_told(&self, told: &Told) {
        self.append(Record {
            op: Some(told.event.clone()),
            at_ms: self.now,
            kind: "run".into(),
            task: Some(told.step.clone()),
            text: format!("Its owner was told: {}", told.what),
            ..Default::default()
        });
    }
}

fn is_asked(step: &Step, t: &Task) -> bool {
    let own = t.id.rsplit_once('/').map(|(_, own)| own);
    let of = step.review.as_ref().filter(|r| r.required);
    of.is_some_and(|r| Some(&*r.of) == own) && t.wait.as_ref().is_some_and(|w| w.on == On::Review)
}

/// A review comes after what it reviews, whether the plan says so or not.
pub(crate) fn comes_after(s: &Step) -> Vec<&str> {
    let of = s.review.as_ref().map(|r| &*r.of);
    let mut out: Vec<&str> = s.after.iter().map(|a| &**a).collect();
    out.extend(of.filter(|of| !s.after.iter().any(|a| a == of)));
    out
}

fn on_steps(s: &Step, open: &[(&str, At)]) -> Wait {
    let broken: Vec<String> = open
        .iter()
        .filter(|(_, at)| matches!(at, At::Failed | At::Cancelled | At::Held))
        .map(|(id, at)| format!("{id} is {}", at.word()))
        .collect();
    let mut what = format!("it comes after {}", comes_after(s).join(", "));
    if !broken.is_empty() {
        what.push_str(&format!(", and {}", broken.join(", ")));
    }
    Wait {
        on: On::Steps,
        what,
        until_ms: None,
        looks: 0,
    }
}

#[cfg(test)]
#[path = "steps_tests.rs"]
mod tests;
