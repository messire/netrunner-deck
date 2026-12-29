//! What may be done with a task, by whom, and what the ledger says of it. The
//! server's glue gives the tasks, the ledger and the time; it starts and ends
//! programs, this only writes down what holds before it does.
//!
//! A task goes on after a turn, a session and a server. Only its owner's word
//! ends it. What an earlier attempt still says is kept as late and changes nothing.

use deck_constructs::book::{Shown, Subject};
use deck_constructs::ledger::{clean, note_as, Ledger, Record};
use deck_constructs::turn::At;
use serde_json::{json, Value};

use crate::brief::Worktree;
use crate::effects;
use crate::policy::{strictest, Class, Rules};
use crate::route::Choice;
use crate::task::{
    attempt_id, file_name, is_step, read_mark, Attempt, EffectSaid, Fence, Handover, Note, On,
    Open, RoleRef, Show, StoreError, Switch, Task, Tasks, Wait,
};
use crate::tree::Left;

/// The code and the words, as the methods answer it.
pub type Refused = (&'static str, String);

/// How deep steps may have steps.
pub(crate) const DEEP: usize = 4;

/// Who calls. Neither: the user, in Deck.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct By {
    pub pane: Option<String>,
    /// Of the caller's environment (`run::MARK_ENV`).
    pub mark: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Is {
    User,
    /// The attempt that works on a task above it.
    Owner,
    /// The attempt that works on it now.
    Worker,
    /// An attempt of before.
    Late,
    Other,
}

/// What the next attempt is started with.
#[derive(Debug, Clone, Default)]
pub struct Start {
    pub choice: Choice,
    pub pane: String,
    pub session: String,
    pub role: Option<RoleRef>,
    pub kit: Option<String>,
    /// Why it is another one than before.
    pub why: String,
}

pub struct Desk<'a> {
    pub tasks: &'a dyn Tasks,
    pub ledger: Option<&'a Ledger>,
    /// Cut out of all that is written, beside what looks like one.
    pub secrets: Vec<(String, String)>,
    pub now: u64,
}

fn invalid(why: impl Into<String>) -> Refused {
    ("invalid_params", why.into())
}

pub fn refused(e: StoreError) -> Refused {
    match e {
        StoreError::Missing => ("not_found", "there is no such task".into()),
        StoreError::Stale { rev } => (
            "conflict",
            format!("the task was changed meanwhile (rev {rev}): read it again"),
        ),
        StoreError::Invalid(why) => invalid(why),
        StoreError::Disk(why) => ("disk", why),
    }
}

/// The tasks above this one, the nearest first.
fn above(id: &str) -> impl Iterator<Item = &str> {
    std::iter::successors(id.rsplit_once('/'), |(up, _)| up.rsplit_once('/')).map(|(up, _)| up)
}

impl Desk<'_> {
    pub fn get(&self, id: &str) -> Result<Task, Refused> {
        self.tasks.get(id).map_err(refused)
    }

    /// On disk, then in the ledger. What a crash leaves between the two is
    /// made up for by [`Desk::loaded`].
    pub fn put(&self, task: &Task) -> Result<Task, Refused> {
        let task = self.tasks.put(task).map_err(refused)?;
        self.tell(&task);
        Ok(task)
    }

    fn tell(&self, task: &Task) {
        for r in history(task) {
            self.append(r);
        }
    }

    pub(crate) fn append(&self, r: Record) {
        let Some(ledger) = self.ledger else { return };
        if r.op.as_ref().is_some_and(|op| ledger.has(op)) {
            return;
        }
        if let Err(e) = ledger.append(r, &self.secrets) {
            // The task's file has it, and the next start tries again.
            eprintln!("{e}");
        }
    }

    pub(crate) fn clean(&self, text: &str) -> String {
        clean(text.trim(), &self.secrets)
    }

    fn is(&self, task: &Task, by: &By) -> Result<Is, Refused> {
        if by.pane.is_none() && by.mark.is_none() {
            return Ok(Is::User);
        }
        let mark = by.mark.as_deref().and_then(read_mark);
        // Whose attempt is it, if any: now, or before?
        let of = |t: &Task| -> Option<bool> {
            let now = t.attempt.as_ref().filter(|a| a.ended_ms.is_none());
            match (&by.mark, &mark) {
                (Some(_), Some((who, _, token))) => {
                    (*who == crate::task::who(&t.id)).then(|| t.current(token))
                }
                // A bot's.
                (Some(_), None) => None,
                (None, _) => now
                    .filter(|a| a.unmarked && Some(&a.pane) == by.pane.as_ref())
                    .map(|_| true),
            }
        };
        if let Some(now) = of(task) {
            return Ok(if now { Is::Worker } else { Is::Late });
        }
        for id in above(&task.id) {
            match self.tasks.get(id) {
                Ok(t) => match of(&t) {
                    Some(true) => return Ok(Is::Owner),
                    Some(false) => return Ok(Is::Late),
                    None => {}
                },
                Err(StoreError::Missing) => {}
                Err(e) => return Err(refused(e)),
            }
        }
        Ok(Is::Other)
    }

    /// The task, if the caller may change it and it is not over.
    pub(crate) fn mine(&self, id: &str, by: &By, what: &str) -> Result<Task, Refused> {
        let task = self.get(id)?;
        match self.is(&task, by)? {
            Is::User | Is::Owner | Is::Worker => {}
            Is::Late => {
                self.append(Record {
                    at_ms: self.now,
                    kind: "run".into(),
                    action: Some("late".into()),
                    task: Some(task.id.clone()),
                    run: by
                        .mark
                        .as_deref()
                        .and_then(read_mark)
                        .map(|(_, n, _)| attempt_id(id, n)),
                    text: self.clean(what),
                    data: json!({ "what": "late" }),
                    ..Default::default()
                });
                return Err((
                    "late",
                    "another attempt works on this task by now: what you say is noted and changes nothing. Stop here".into(),
                ));
            }
            Is::Other => return Err((
                "not_yours",
                "only the user, the session that works on the task and the one above it change it"
                    .into(),
            )),
        }
        if over(&task) {
            return Err(("not_open", format!("the task is {}", task.at.word())));
        }
        Ok(task)
    }

    /// The open task whose attempt this caller is.
    pub fn of_caller(&self, by: &By) -> Result<Option<Task>, Refused> {
        if *by == By::default() {
            return Ok(None);
        }
        for t in self.tasks.all().map_err(refused)? {
            if !over(&t) && t.attempt.is_some() && self.is(&t, by)? == Is::Worker {
                return Ok(Some(t));
            }
        }
        Ok(None)
    }

    /// Begins a task. Out of an attempt it is a step of that one's task, and
    /// within its limits and class. `here`: the caller's own session is its
    /// first attempt. The same id again is the same task.
    pub fn open(
        &self,
        o: &Open,
        by: &By,
        here: Option<Attempt>,
        folder: Option<Class>,
        policy_digest: Option<String>,
    ) -> Result<Task, Refused> {
        let mut above = self.of_caller(by)?;
        if above.is_none() && by.mark.as_deref().and_then(read_mark).is_some() {
            // Else it would begin one without the limits and the class it had.
            let why = "the task this session worked on is over, or another attempt works on it by now. Stop here";
            return Err(("late", why.into()));
        }
        if let (true, Some(up)) = (o.here, &above) {
            if o.id.as_ref() == Some(&up.id) {
                return Ok(up.clone());
            }
            let why = "this session works on a task already: a step of it is one for a worker";
            return Err(("in_use", why.into()));
        }
        let id = match (&o.id, &above) {
            (Some(id), Some(up)) => {
                if !is_step(id) {
                    return Err(invalid(
                        "a step's id is of a-z, 0-9 and -, and not a1, a2 …",
                    ));
                }
                format!("{}/{id}", up.id)
            }
            (Some(id), None) => {
                let fits = |c: char| c.is_ascii_alphanumeric() || c == '-';
                if id.is_empty() || id.len() > 64 || !id.chars().all(fits) {
                    return Err(invalid(
                        "a task's id is the uuid of the message that began it",
                    ));
                }
                id.clone()
            }
            (None, Some(up)) => {
                // Also one its parent does not know of has the number.
                let free = |id: &String| {
                    let there = self.tasks.get(id);
                    !up.children.contains(id) && matches!(there, Err(StoreError::Missing))
                };
                let mut all = (1..).map(|n| format!("{}/s{n}", up.id));
                all.find(free).expect("without an end")
            }
            (None, None) => uuid(),
        };
        match self.tasks.get(&id) {
            Ok(there) => {
                if let Some(up) = above.as_mut().filter(|up| !up.children.contains(&id)) {
                    up.children.push(id);
                    self.put(up)?;
                }
                return Ok(there);
            }
            Err(StoreError::Missing) => {}
            Err(e) => return Err(refused(e)),
        }
        if id.matches('/').count() > DEEP {
            return Err(invalid(
                "steps of steps end here: do it, or say what is missing",
            ));
        }
        let (title, goal) = (self.clean(&o.title), self.clean(&o.goal));
        if goal.is_empty() {
            return Err(invalid("a task needs a goal"));
        }
        let title = if title.is_empty() { &goal } else { &title };
        let cwd = o
            .cwd
            .clone()
            .or_else(|| above.as_ref().map(|t| t.cwd.clone()));
        let up_class = above.as_ref().and_then(|t| t.class);
        let task = Task {
            title: deck_constructs::ledger::short(title, 200),
            goal,
            limits: above
                .as_ref()
                .map_or(o.limits, |t| o.limits.within(t.limits)),
            accept: o.accept.iter().map(|a| self.clean(a)).collect(),
            class: strictest([o.class, folder, up_class]),
            rules: o.rules.clone().filter(|r| *r != Rules::default()),
            policy_digest,
            cwd: cwd.ok_or_else(|| invalid("a task needs a folder"))?,
            parent: above.as_ref().map(|t| t.id.clone()),
            priority: o.priority.map(|p| p.min(9)),
            role: o.role.clone(),
            fixed: o.fixed.clone(),
            created_ms: self.now,
            moved_ms: self.now,
            at: if here.is_some() {
                At::Running
            } else {
                At::Queued
            },
            attempt: here.map(|a| Attempt {
                n: 1,
                since_ms: self.now,
                ended_ms: None,
                unmarked: true,
                ..a
            }),
            id,
            ..Default::default()
        };
        let task = self.put(&task)?;
        if let Some(mut up) = above {
            // A crash before this is mended by `loaded`: the step names its parent.
            up.children.push(task.id.clone());
            self.put(&up)?;
        }
        Ok(task)
    }

    pub fn show(&self, id: &str) -> Result<Show, Refused> {
        let task = self.get(id)?;
        let mut children = Vec::new();
        for id in &task.children {
            if let Ok(t) = self.tasks.get(id) {
                children.push(t.short());
            }
        }
        Ok(Show {
            task: task.shown(),
            children,
        })
    }

    /// What a session writes down on its way; `next` stands in the task, too.
    pub fn note(&self, n: &Note, params: &Value, by: &By) -> Result<Task, Refused> {
        let mut task = self.mine(&n.id, by, &n.text)?;
        let ledger = self
            .ledger
            .ok_or(("disk", "this server has no ledger now".to_string()))?;
        let of = Record {
            at_ms: self.now,
            task: Some(task.id.clone()),
            run: task.run(),
            ..Default::default()
        };
        if n.kind != "next" {
            note_as(ledger, &self.secrets, of, params)?;
            return Ok(task);
        }
        let next = self.clean(&n.text);
        if next.is_empty() {
            return Err(invalid("text is required"));
        }
        task.next = Some(deck_constructs::ledger::short(&next, 2000));
        self.put(&task)
    }

    /// Somebody looked at the target of an effect nobody knew the end of.
    pub fn effect(&self, e: &EffectSaid, by: &By) -> Result<Task, Refused> {
        let mut task = self.mine(&e.id, by, &e.proof)?;
        let proof = self.clean(&e.proof);
        if proof.is_empty() {
            return Err(invalid("--proof: what the target itself answered"));
        }
        let Some(effect) = task.effects.iter_mut().find(|x| x.id == e.effect) else {
            return Err(("not_found", format!("the task has no effect {}", e.effect)));
        };
        if effects::again(effect) != effects::Again::AfterProof {
            return Err(("not_open", format!("{} has a clear end already", e.effect)));
        }
        let state = match e.done {
            true => effects::State::Done,
            false => effects::State::NotDone,
        };
        let of = |known: &effects::Effect| known.id == e.effect;
        effects::once::end(&mut task, state, Some(&proof), self.now, of);
        let waits = task.wait.as_ref().is_some_and(|w| w.on == On::Effect);
        if waits && task.effects_open.is_empty() {
            self.goes_on(&mut task);
        }
        self.put(&task)
    }

    /// Nothing holds it any more: it works on, or its next attempt may start.
    pub fn goes_on(&self, task: &mut Task) {
        let works = task.attempt.as_ref().is_some_and(|a| a.ended_ms.is_none());
        let begun = task.attempt.is_some();
        self.moves(
            task,
            match (works, begun) {
                (true, _) => At::Running,
                (false, true) => At::Interrupted,
                (false, false) => At::Queued,
            },
            None,
        );
    }

    pub fn moves(&self, task: &mut Task, at: At, wait: Option<Wait>) {
        if task.at != at {
            task.moved_ms = self.now;
        }
        (task.at, task.wait) = (at, wait);
    }

    /// The owner's word that it is done. A turn's end is none.
    pub fn done(&self, id: &str, rev: Option<u64>, result: &str, by: &By) -> Result<Task, Refused> {
        self.done_in(id, rev, result, by, None)
    }

    /// As [`Desk::done`]. `state`: `review::tree` of its folder, if what its
    /// reviews said yes to is to be compared with that.
    pub fn done_in(
        &self,
        id: &str,
        rev: Option<u64>,
        result: &str,
        by: &By,
        state: Option<&str>,
    ) -> Result<Task, Refused> {
        let mut task = self.mine(id, by, result)?;
        same_rev(&task, rev)?;
        let result = self.clean(result);
        if result.is_empty() {
            return Err(invalid("result: what came out"));
        }
        if !task.effects_open.is_empty() {
            return Err((
                "not_ready",
                format!(
                    "nobody knows how {} ended: look at the target first (task effect)",
                    task.effects_open.join(", ")
                ),
            ));
        }
        // A step of its plan that is not there yet is not over either.
        self.grow(&task)?;
        let mut open = Vec::new();
        for id in &task.children {
            match self.tasks.get(id) {
                Ok(t) if over(&t) => {}
                Err(StoreError::Missing) => {}
                Ok(_) => open.push(id.as_str()),
                Err(e) => return Err(refused(e)),
            }
        }
        if !open.is_empty() {
            let why = format!("these steps are not over: {}", open.join(", "));
            return Err(("not_ready", why));
        }
        // The last question: a no sends reviewers to work again.
        if let Some(state) = state {
            self.passed_still(&task, state)?;
        }
        self.ends(&mut task);
        task.result = Some(result);
        let user = self.is(&task, by)? == Is::User;
        if let Some((up, step)) = self.in_plan(&task)?.filter(|_| !user) {
            if step.review.is_some() {
                let what = "say what you found: task review";
                return Err(("not_ready", what.into()));
            }
            // With its yes it is done, and with its findings it goes on. A
            // reviewer that was given up says neither.
            let asked = crate::review::required(&up, &task);
            let there = asked.filter(|s| {
                let of = self.tasks.get(&format!("{}/{}", up.id, s.id));
                !of.is_ok_and(|t| t.at == At::Cancelled)
            });
            if let Some(s) = there {
                let what = format!("{} says whether it is done", s.id);
                let wait = crate::review::on_review(what);
                self.moves(&mut task, At::Waiting, Some(wait));
                return self.put(&task);
            }
        }
        self.moves(&mut task, At::Done, None);
        self.put(&task)
    }

    /// Given up, with all its steps; the task itself is the first of the answer.
    /// What still runs of them is the caller's to end.
    pub fn cancel(&self, id: &str, rev: Option<u64>, by: &By) -> Result<Vec<Task>, Refused> {
        let mut task = self.mine(id, by, "it is given up")?;
        same_rev(&task, rev)?;
        let mut out = Vec::new();
        // The task itself is the last: as long as it is open, this can be said again.
        let below = format!("{id}/");
        for mut t in self.tasks.all().map_err(refused)? {
            if t.id.starts_with(&below) && !over(&t) {
                self.ends(&mut t);
                self.moves(&mut t, At::Cancelled, None);
                out.push(self.put(&t)?);
            }
        }
        self.ends(&mut task);
        self.moves(&mut task, At::Cancelled, None);
        out.insert(0, self.put(&task)?);
        Ok(out)
    }

    pub(crate) fn ends(&self, task: &mut Task) {
        if let Some(a) = task.attempt.as_mut().filter(|a| a.ended_ms.is_none()) {
            a.ended_ms = Some(self.now);
            let (n, since) = (a.n, a.since_ms);
            if !a.session.is_empty() && !task.sessions.contains(&a.session) {
                task.sessions.push(a.session.clone());
            }
            // Of what it had begun outside nobody knows the end.
            let run = attempt_id(&task.id, n);
            let of = |e: &effects::Effect| e.state == effects::State::Begun && e.attempt == run;
            effects::once::end(task, effects::State::Unknown, None, self.now, of);
            task.worked_ms += self.now.saturating_sub(since);
        }
    }

    // ---- attempts, for whoever starts and ends programs ----

    /// The attempt `n` ended without the task being done: its program is gone,
    /// or is about to be ended. `tree` is what it left in the folder.
    pub fn cut(
        &self,
        id: &str,
        n: u32,
        why: &str,
        tree: Option<&Worktree>,
    ) -> Result<Task, Refused> {
        let mut task = self.get(id)?;
        let now = task
            .attempt
            .as_ref()
            .is_some_and(|a| a.n == n && a.ended_ms.is_none());
        if !now || over(&task) {
            return Ok(task);
        }
        self.ends(&mut task);
        // One that is held stays so: the reason has not changed.
        if !matches!(task.at, At::Held | At::Waiting) {
            self.moves(&mut task, At::Interrupted, None);
        }
        let run = attempt_id(id, n);
        self.append(Record {
            op: Some(format!("{run}/end")),
            at_ms: self.now,
            kind: "run".into(),
            task: Some(id.into()),
            run: Some(run),
            text: format!(
                "The attempt ended before the task was done: {}",
                self.clean(why)
            ),
            data: json!({ "what": "cut", "ok": false, "worktree": tree }),
            ..Default::default()
        });
        self.put(&task)
    }

    /// It changes hands: the attempt of now ends, and the next one begins as
    /// soon as its turn comes. `to` stays until it is said otherwise; without
    /// it the router says to whom.
    pub fn handover(&self, h: &Handover, by: &By) -> Result<Task, Refused> {
        let mut task = self.mine(&h.id, by, &h.why)?;
        same_rev(&task, Some(h.rev))?;
        task.fixed = h.to.clone();
        let mut task = self.put(&task)?;
        if let Some(a) = &task.attempt {
            let why = format!("it changes hands: {}", h.why);
            task = self.cut(&task.id, a.n, &why, None)?;
        }
        // An effect, a review or a step it waits for is another matter.
        let on = task.wait.as_ref().map(|w| w.on);
        let other = matches!(on, Some(On::Effect | On::Review | On::Steps));
        if matches!(task.at, At::Held | At::Waiting | At::Failed) && !other {
            self.again(&mut task)?;
            task = self.put(&task)?;
        }
        Ok(task)
    }

    /// Writes the next attempt down before its program starts, with a token of
    /// its own: from now on the one before is late. `left` is what runs of the
    /// one before; unless it is gone, the task is held. The caller has asked
    /// policy, router and room.
    pub fn begin(&self, id: &str, rev: u64, start: &Start, left: &Left) -> Result<Task, Refused> {
        let mut task = self.get(id)?;
        same_rev(&task, Some(rev))?;
        if over(&task) {
            return Err(("not_open", format!("the task is {}", task.at.word())));
        }
        let had = task.attempt.clone();
        if had.is_some() && *left != Left::Gone {
            let what = left_words(left);
            self.held(&mut task, On::Tree, what.clone());
            self.put(&task)?;
            return Err(("not_ready", what));
        }
        let n = had.as_ref().map_or(0, |a| a.n) + 1;
        if let Some(most) = task.limits.attempts.filter(|most| n > *most) {
            let what = format!("all of its {most} attempts are used");
            self.held(&mut task, On::Limit, what.clone());
            self.put(&task)?;
            return Err(("not_ready", what));
        }
        self.ends(&mut task);
        if let Some(from) = had.as_ref().map(choice).filter(|c| *c != start.choice) {
            task.switches.push(Switch {
                at_ms: self.now,
                from,
                to: start.choice.clone(),
                why: self.clean(&start.why),
            });
        }
        task.attempt = Some(Attempt {
            n,
            pane: start.pane.clone(),
            session: start.session.clone(),
            provider: start.choice.provider.clone(),
            account: start.choice.account.clone(),
            model: start.choice.model.clone(),
            role: start.role.clone(),
            kit: start.kit.clone(),
            since_ms: self.now,
            ended_ms: None,
            unmarked: false,
            token: Fence::new(),
        });
        self.moves(&mut task, At::Starting, None);
        self.put(&task)
    }

    /// The program of attempt `n` is there.
    pub fn up(&self, id: &str, n: u32) -> Result<Task, Refused> {
        let mut task = self.get(id)?;
        if task.at != At::Starting || task.attempt.as_ref().is_none_or(|a| a.n != n) {
            return Ok(task);
        }
        self.moves(&mut task, At::Running, None);
        self.put(&task)
    }

    pub fn held(&self, task: &mut Task, on: On, what: String) {
        let wait = Wait {
            on,
            what,
            until_ms: None,
            looks: 0,
        };
        self.moves(task, At::Held, Some(wait));
    }

    /// At the start of the server, and again until all is known. `runs`: is
    /// this attempt's program there ([`there`])? What the ledger lacks is
    /// appended, a step whose parent does not know it is put there, and one that
    /// was to start and has no program goes back to the queue. The answer: those
    /// whose program is there and which may never have been told what to do. They
    /// are started once more, which starts nothing twice and says it once.
    pub fn loaded(&self, runs: impl Fn(&Task) -> Option<bool>) -> Result<Vec<Task>, Refused> {
        let mut untold = Vec::new();
        for mut task in self.tasks.all().map_err(refused)? {
            self.tell(&task);
            if let Some(mut up) = task.parent.as_ref().and_then(|p| self.tasks.get(p).ok()) {
                if !up.children.contains(&task.id) {
                    up.children.push(task.id.clone());
                    self.put(&up)?;
                }
            }
            let works = matches!(task.at, At::Starting | At::Running);
            let Some(a) = task
                .attempt
                .clone()
                .filter(|a| works && a.ended_ms.is_none())
            else {
                continue;
            };
            match (runs(&task), task.at) {
                (Some(true), At::Starting) => untold.push(task),
                (Some(false), At::Starting) => {
                    self.ends(&mut task);
                    self.moves(
                        &mut task,
                        if a.n == 1 {
                            At::Queued
                        } else {
                            At::Interrupted
                        },
                        None,
                    );
                    self.put(&task)?;
                }
                (Some(false), _) => {
                    self.cut(
                        &task.id,
                        a.n,
                        "its program was gone when the server came back",
                        None,
                    )?;
                }
                _ => {}
            }
        }
        Ok(untold)
    }

    /// What was asked of the user or answered by them, once in each state.
    pub fn held_so(&self, h: &Shown) {
        let Subject::Task { task, attempt } = &h.subject else {
            return;
        };
        let state = json!(h.state);
        let state = state.as_str().unwrap_or("");
        let words = h.text.as_ref().map_or(String::new(), |t| format!(": {t}"));
        self.append(Record {
            op: Some(format!("{task}/hold/{}/{state}", h.id)),
            at_ms: self.now,
            kind: "hold".into(),
            task: Some(task.clone()),
            run: Some(attempt.clone()),
            text: self.clean(&format!(
                "{} is {state}{words}. {}: {}",
                h.id, h.rule, h.risk
            )),
            data: json!({ "hold": h.id, "state": state, "rule": h.rule, "tool": h.tool }),
            ..Default::default()
        });
    }

    /// What attempt `n` was given, by its hash.
    pub fn given(&self, id: &str, n: u32, kit: &str) -> Result<Task, Refused> {
        let mut task = self.get(id)?;
        match task
            .attempt
            .as_mut()
            .filter(|a| a.n == n && a.ended_ms.is_none())
        {
            // A host asks each time it starts the program.
            Some(a) if a.kit.as_deref() != Some(kit) => a.kit = Some(kit.into()),
            _ => return Ok(task),
        }
        self.put(&task)
    }
}

/// Does an attempt of before the server run? A host that comes back starts the
/// program again by itself, with its conversation: only when it is `late` is
/// "gone" the truth.
pub fn there(left: &Left, late: bool) -> Option<bool> {
    match left {
        Left::Runs(_) => Some(true),
        Left::Gone => late.then_some(false),
        Left::CannotTell(_) => None,
    }
}

/// Is nothing more to come? A failed one waits for a word.
pub fn over(task: &Task) -> bool {
    task.at.over()
}

pub fn choice(a: &Attempt) -> Choice {
    Choice {
        provider: a.provider.clone(),
        account: a.account.clone(),
        model: a.model.clone(),
    }
}

pub(crate) fn left_words(left: &Left) -> String {
    match left {
        Left::Runs(n) => format!("{n} processes of the attempt before still run"),
        Left::CannotTell(why) => {
            format!("whether the attempt before still runs cannot be told: {why}")
        }
        Left::Gone => String::new(),
    }
}

pub(crate) fn same_rev(task: &Task, rev: Option<u64>) -> Result<(), Refused> {
    match rev {
        Some(r) if r != task.rev => Err(refused(StoreError::Stale { rev: task.rev })),
        _ => Ok(()),
    }
}

pub(crate) fn uuid() -> String {
    let r = deck_constructs::runs::random();
    format!(
        "{}-{}-4{}-8{}-{}",
        &r[..8],
        &r[8..12],
        &r[13..16],
        &r[17..20],
        &r[20..32]
    )
}

/// All that the task's file says as records. Each has its `op`, so that it
/// stands in the ledger once however often this is told.
pub fn history(t: &Task) -> Vec<Record> {
    let of = |op: String, kind: &str, at_ms: u64, text: String, data: Value| Record {
        op: Some(format!("{}/{op}", t.id)),
        at_ms,
        kind: kind.into(),
        task: Some(t.id.clone()),
        parent: t.parent.clone(),
        text,
        data,
        ..Default::default()
    };
    let word = |v: &str| deck_constructs::digest(v.as_bytes())[..12].to_string();
    let mut out = Vec::new();
    let goal =
        json!({ "accept": t.accept, "limits": t.limits, "class": t.class, "rules": t.rules });
    out.push(of(
        format!("goal/{}", word(&format!("{}{goal}", t.goal))),
        "decision",
        t.created_ms,
        format!("Goal: {}", t.goal),
        goal,
    ));
    for (n, s) in t.switches.iter().enumerate() {
        let name = |c: &Choice| match &c.model {
            Some(m) => format!("{}/{m}", c.provider),
            None => c.provider.clone(),
        };
        out.push(of(
            format!("switch/{}", n + 1),
            "decision",
            s.at_ms,
            format!(
                "It went from {} to {}: {}",
                name(&s.from),
                name(&s.to),
                s.why
            ),
            json!({ "from": s.from, "to": s.to }),
        ));
    }
    if let Some(a) = &t.attempt {
        let run = |r: Record| Record { run: t.run(), ..r };
        let data = json!({
            "what": "attempt", "provider": a.provider, "account": a.account, "model": a.model, "session": a.session,
            "kit": a.kit,
        });
        let text = format!("Attempt {} on {}", a.n, a.provider);
        out.push(run(of(format!("a{}", a.n), "run", a.since_ms, text, data)));
        if let Some(role) = &a.role {
            let text = format!("{}@{}", role.id, role.version);
            let data = json!({ "hash": role.hash });
            out.push(run(of(
                format!("a{}/role", a.n),
                "role",
                a.since_ms,
                text,
                data,
            )));
        }
    }
    for e in &t.effects {
        let state = json!(e.state).as_str().unwrap_or_default().to_string();
        let mut text = format!("{} {}: {state}", e.id, e.kind.word());
        if let Some(proof) = &e.proof {
            text.push_str(&format!(". The target says: {proof}"));
        }
        out.push(Record {
            run: Some(e.attempt.clone()),
            ..of(
                format!("effect/{}/{state}", e.id),
                "effect",
                e.ended_ms.unwrap_or(e.at_ms),
                text,
                json!({ "kind": e.kind, "target": e.target, "tool": e.tool, "digest": e.digest }),
            )
        });
    }
    for r in &t.reviews {
        out.push(Record {
            run: Some(r.by.clone()),
            ..of(
                format!("review/{}", r.id),
                "review",
                r.at_ms,
                crate::review::words(r),
                json!(r),
            )
        });
    }
    if let Some(next) = &t.next {
        let op = format!("next/{}", word(next));
        out.push(Record {
            run: t.run(),
            ..of(op, "next", t.moved_ms, next.clone(), Value::Null)
        });
    }
    if let Some(result) = &t.result {
        out.push(Record {
            run: t.run(),
            ..of(
                "result".into(),
                "result",
                t.moved_ms,
                result.clone(),
                Value::Null,
            )
        });
    }
    let why = t.wait.as_ref().map(|w| format!(": {}", w.what));
    out.push(of(
        format!("at/{}/{}", t.moved_ms, t.at.word()),
        "task",
        t.moved_ms,
        format!("{} is {}{}", t.title, t.at.word(), why.unwrap_or_default()),
        json!({ "state": t.at, "wait": t.wait, "file": file_name(&t.id) }),
    ));
    out
}

#[cfg(test)]
#[path = "desk_tests.rs"]
mod tests;
