//! Once: an effect is on disk before the call that has it runs, and what is
//! there already, or may be, is not done again (ADR 0018).

use super::{again, before, settle, Again, Effect, Kind, Seen, State, Target};
use crate::task::{attempt_id, Fence, StoreError, Task, Tasks};

/// One effect of a call that is about to run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Begins {
    pub kind: Kind,
    /// Taken before the call: afterwards the branch may be another one.
    pub target: Option<Target>,
}

/// So often somebody else may write the task between our reading and writing.
const TRIES: u32 = 20;

const LATE: &str =
    "another attempt works on this task now, so nothing of this one runs any more: end your turn";

/// The task and the attempt's number a mark names, if that attempt works now.
/// `Err`: in the words the session is told.
pub fn whose(tasks: &dyn Tasks, mark: &str) -> Result<Task, String> {
    let (who, n, token) = crate::task::read_mark(mark).ok_or("this is no attempt of a task")?;
    let all = tasks
        .all()
        .map_err(|e| format!("the tasks cannot be read: {e:?}"))?;
    let named =
        |t: &Task| who == format!("task-{}", &deck_constructs::digest(t.id.as_bytes())[..16]);
    let task = all
        .into_iter()
        .find(named)
        .ok_or("its task is not there any more")?;
    let now = task.attempt.as_ref().is_some_and(|a| a.n == n);
    if !now || !task.current(&token) {
        return Err(LATE.into());
    }
    Ok(task)
}

/// Changes the task as it is on disk now.
fn change<T>(
    tasks: &dyn Tasks,
    id: &str,
    mut f: impl FnMut(&mut Task) -> Result<T, String>,
) -> Result<T, String> {
    for _ in 0..TRIES {
        let mut task = tasks
            .get(id)
            .map_err(|e| format!("the task cannot be read: {e:?}"))?;
        let out = f(&mut task)?;
        match tasks.put(&task) {
            Ok(_) => return Ok(out),
            Err(StoreError::Stale { .. }) => {}
            Err(e) => return Err(format!("it could not be written down ({e:?})")),
        }
    }
    Err("it could not be written down: the task changes all the time".into())
}

fn told(e: &Effect) -> String {
    let what = e
        .target
        .as_ref()
        .map_or("a target nobody could read".into(), |t| match t {
            Target::Ref { remote, name } => format!("{name} at {remote}"),
            Target::Head { repo, branch } => format!("{branch} in {repo}"),
            Target::Number { repo, number } => format!("{repo}#{number}"),
            Target::Package { name, version } => format!("{name} {version}"),
            Target::Named { name } => name.clone(),
        });
    format!("{} ({}: {what})", e.id, e.kind.word())
}

/// Is none of them there already, and none unclear? `Err`: in the words the
/// session is told.
pub fn may_begin(task: &Task, all: &[Begins]) -> Result<(), String> {
    for b in all {
        if let Some(first) = before(&task.effects, b.kind, b.target.as_ref()) {
            let proof = first
                .proof
                .as_ref()
                .map_or(String::new(), |p| format!(": {p}"));
            return Err(match again(first) {
                Again::Exists => format!(
                    "it is there already, made as {}{proof}. Go on with that one",
                    told(first)
                ),
                _ => format!(
                    "nobody knows whether {} was done. Look at the target itself, then say what it answers: \
`deck-server task effect {} --done|--not-done --proof \"...\"`",
                    told(first),
                    first.id
                ),
            });
        }
    }
    Ok(())
}

/// All of them are `begun` on disk when it returns. `Err`: none is, and the
/// call must not run.
pub fn begin(
    tasks: &dyn Tasks,
    id: &str,
    token: &Fence,
    tool: &str,
    digest: &str,
    all: &[Begins],
    now: u64,
) -> Result<(), String> {
    if all.is_empty() {
        return Ok(());
    }
    change(tasks, id, |task| {
        if !task.current(token) {
            return Err(LATE.into());
        }
        let attempt = task.run().unwrap_or_default();
        may_begin(task, all)?;
        for b in all {
            let effect = Effect {
                id: format!("E{}", task.effects.len() + 1),
                kind: b.kind,
                target: b.target.clone(),
                state: State::Begun,
                attempt: attempt.clone(),
                tool: tool.into(),
                digest: digest.into(),
                at_ms: now,
                ..Default::default()
            };
            task.effects_open.push(effect.id.clone());
            task.effects.push(effect);
        }
        Ok(())
    })
}

pub(crate) fn end(
    task: &mut Task,
    state: State,
    proof: Option<&str>,
    now: u64,
    of: impl Fn(&Effect) -> bool,
) -> usize {
    let mut ended = 0;
    for e in task.effects.iter_mut().filter(|e| of(e)) {
        ended += 1;
        (e.state, e.ended_ms) = (state, Some(now));
        if let Some(p) = proof {
            e.proof = Some(p.into());
        }
        if state != State::Unknown {
            task.effects_open.retain(|o| *o != e.id);
        }
    }
    ended
}

/// The call is over, as the hook saw it. What an attempt says that does not
/// work any more is late and changes nothing: `false`.
pub fn ended(
    tasks: &dyn Tasks,
    id: &str,
    token: &Fence,
    digest: &str,
    seen: Seen,
    proof: Option<&str>,
    now: u64,
) -> Result<bool, String> {
    change(tasks, id, |task| {
        if !task.current(token) {
            return Ok(false);
        }
        let run = task.run().unwrap_or_default();
        let of = |e: &Effect| e.state == State::Begun && e.digest == digest && e.attempt == run;
        Ok(end(task, settle(seen), proof, now, of) > 0)
    })
}

/// Attempt `n` was cut or is over: of what it had begun nobody knows the end.
pub fn cut(tasks: &dyn Tasks, id: &str, n: u32, now: u64) -> Result<(), String> {
    let run = attempt_id(id, n);
    change(tasks, id, |task| {
        end(task, State::Unknown, None, now, |e| {
            e.state == State::Begun && e.attempt == run
        });
        Ok(())
    })
}

/// Somebody looked at the target: `proof` is what it answered.
pub fn looked(
    tasks: &dyn Tasks,
    id: &str,
    effect: &str,
    done: bool,
    proof: &str,
    now: u64,
) -> Result<Task, String> {
    let proof = proof.trim();
    if proof.is_empty() {
        return Err("say what the target answered".into());
    }
    change(tasks, id, |task| {
        let state = if done { State::Done } else { State::NotDone };
        let of = |e: &Effect| e.id == effect && matches!(e.state, State::Begun | State::Unknown);
        match end(task, state, Some(proof), now, of) {
            0 => Err(format!("{effect} is no open effect of this task")),
            _ => Ok(()),
        }
    })?;
    tasks
        .get(id)
        .map_err(|e| format!("the task cannot be read: {e:?}"))
}

#[cfg(test)]
mod tests {
    use super::super::{target, Named};
    use super::*;
    use crate::fake::MemoryTasks;
    use crate::task::{mark, Attempt};
    use deck_agent::guard::deeds;
    use serde_json::json;
    use std::cell::RefCell;
    use std::sync::atomic::Ordering;

    /// How the call ends, and whether the host did it before that.
    #[derive(Clone, Copy)]
    enum End {
        Ok,
        MadeThenFails,
        Background,
        Cut,
    }

    #[derive(Default)]
    struct World {
        tasks: MemoryTasks,
        /// The pull requests the host has.
        prs: RefCell<Vec<Target>>,
    }

    impl World {
        fn new() -> World {
            let w = World::default();
            let task = Task {
                id: "t".into(),
                ..Default::default()
            };
            w.tasks.put(&task).unwrap();
            w.attempt(1);
            w
        }

        /// The next attempt takes over; its token.
        fn attempt(&self, n: u32) -> Fence {
            let mut t = self.tasks.get("t").unwrap();
            let token = Fence::new();
            t.attempt = Some(Attempt {
                n,
                token: token.clone(),
                ..Default::default()
            });
            self.tasks.put(&t).unwrap();
            token
        }

        fn token(&self) -> Fence {
            self.tasks.get("t").unwrap().attempt.unwrap().token
        }

        /// A call as the hook takes it: begun, run, ended.
        fn run(&self, token: &Fence, command: &str, dir: &str, how: End) -> Result<(), String> {
            let input =
                json!({ "command": command, "run_in_background": matches!(how, End::Background) });
            let deeds = deeds::deeds("Bash", &input, dir);
            let git = |_: &str, args: &[&str]| match args {
                ["symbolic-ref", ..] => Some("work/a".into()),
                ["remote", _, _, "origin"] => Some("https://host.example/acme/app.git".into()),
                _ => None,
            };
            let all: Vec<Begins> = deeds
                .iter()
                .map(|d| {
                    let kind = match d.kind {
                        "pr" => Kind::Pr,
                        "push" => Kind::Push,
                        other => panic!("{other}"),
                    };
                    let said = Named {
                        kind,
                        place: d.place.clone(),
                        what: d.what.clone(),
                        version: None,
                        dir: d.dir.clone(),
                    };
                    Begins {
                        kind,
                        target: target(&said, &git),
                    }
                })
                .collect();
            begin(&self.tasks, "t", token, "Bash", command, &all, 1)?;
            for b in all.iter().filter(|b| b.kind == Kind::Pr) {
                self.prs.borrow_mut().extend(b.target.clone());
            }
            let seen = Seen {
                ok: Some(!matches!(how, End::MadeThenFails)),
                left: matches!(how, End::Background),
                last: deeds.iter().all(|d| d.last),
                refused: false,
            };
            if !matches!(how, End::Cut) {
                ended(
                    &self.tasks,
                    "t",
                    token,
                    command,
                    seen,
                    Some("https://host.example/pull/1"),
                    2,
                )?;
            }
            Ok(())
        }
    }

    #[test]
    fn whatever_becomes_of_the_first_call_there_is_one_pull_request() {
        for how in [End::Ok, End::MadeThenFails, End::Background, End::Cut] {
            let w = World::new();
            let token = w.token();
            w.run(&token, "gh pr create --title one", "/work/a", how)
                .unwrap();
            for (command, dir) in [
                ("gh pr create --title one", "/work/a"),
                ("gh pr create --title two", "/work/a"),
                ("gh pr create --head work/a --title x", "/work/other"),
                ("cd /work/other && gh pr create --head work/a", "/work/a"),
                ("bash -c 'gh pr create --title x'", "/work/a"),
            ] {
                let no = w.run(&token, command, dir, End::Ok).unwrap_err();
                assert!(no.contains("E1"), "{no}");
            }
            if matches!(how, End::Cut) {
                cut(&w.tasks, "t", 1, 3).unwrap();
            }
            let next = w.attempt(2);
            assert!(w.run(&next, "gh pr create", "/work/a", End::Ok).is_err());
            assert_eq!(w.prs.borrow().len(), 1);
        }
    }

    #[test]
    fn an_unclear_end_is_open_until_somebody_looked() {
        let w = World::new();
        let token = w.token();
        w.run(&token, "gh pr create; true", "/work/a", End::Ok)
            .unwrap();
        let t = w.tasks.get("t").unwrap();
        assert_eq!(
            (t.effects[0].state, t.effects_open.len()),
            (State::Unknown, 1)
        );
        assert!(looked(&w.tasks, "t", "E1", false, " ", 4).is_err());
        let t = looked(
            &w.tasks,
            "t",
            "E1",
            false,
            "no open pull request for work/a",
            4,
        )
        .unwrap();
        assert!(t.effects_open.is_empty());
        w.prs.borrow_mut().clear();
        w.run(&token, "gh pr create", "/work/a", End::Ok).unwrap();
        let no = w
            .run(&token, "gh pr create", "/work/a", End::Ok)
            .unwrap_err();
        assert!(
            no.contains("E2") && no.contains("https://host.example/pull/1"),
            "{no}"
        );
        assert!(
            looked(&w.tasks, "t", "E2", false, "x", 5).is_err(),
            "it is closed"
        );
    }

    #[test]
    fn a_push_that_went_well_may_be_repeated() {
        let w = World::new();
        let token = w.token();
        for _ in 0..2 {
            w.run(&token, "git push origin work/a", "/work/a", End::Ok)
                .unwrap();
        }
        w.run(
            &token,
            "git push origin work/a",
            "/work/a",
            End::MadeThenFails,
        )
        .unwrap();
        assert!(w.run(&token, "git push", "/work/a", End::Ok).is_err());
    }

    #[test]
    fn a_deploy_and_a_tool_go_again_once_they_went_well_and_a_merge_does_not() {
        let one = |kind, state| Effect {
            kind,
            state,
            target: Some(Target::Named { name: "x".into() }),
            ..Default::default()
        };
        for (kind, again) in [
            (Kind::Deploy, true),
            (Kind::Tool, true),
            (Kind::Push, true),
            (Kind::Merge, false),
            (Kind::Publish, false),
        ] {
            let all = [Begins {
                kind,
                target: Some(Target::Named { name: "x".into() }),
            }];
            let of = |state| Task {
                effects: vec![one(kind, state)],
                ..Default::default()
            };
            assert_eq!(may_begin(&of(State::Done), &all).is_ok(), again, "{kind:?}");
            assert!(may_begin(&of(State::Unknown), &all).is_err(), "{kind:?}");
        }
    }

    #[test]
    fn a_full_disk_has_no_effect() {
        let w = World::new();
        let token = w.token();
        w.tasks.full.store(true, Ordering::Relaxed);
        assert!(w.run(&token, "gh pr create", "/work/a", End::Ok).is_err());
        assert!(w.prs.borrow().is_empty());
    }

    #[test]
    fn an_old_token_does_nothing_and_its_late_word_changes_nothing() {
        let w = World::new();
        let old = w.token();
        let data = std::path::Path::new("/data");
        let old_mark = mark(data, "t", 1, &old);
        assert_eq!(whose(&w.tasks, &old_mark).unwrap().id, "t");
        w.run(&old, "gh pr create", "/work/a", End::Cut).unwrap();
        cut(&w.tasks, "t", 1, 3).unwrap();
        let new = w.attempt(2);
        assert!(whose(&w.tasks, &old_mark).is_err());
        assert!(whose(&w.tasks, &mark(data, "t", 2, &new)).is_ok());
        assert!(w
            .run(&old, "git push origin b", "/work/a", End::Ok)
            .is_err());
        let seen = Seen {
            ok: Some(true),
            last: true,
            ..Default::default()
        };
        assert_eq!(
            ended(&w.tasks, "t", &old, "gh pr create", seen, None, 4),
            Ok(false)
        );
        assert_eq!(w.tasks.get("t").unwrap().effects[0].state, State::Unknown);
    }
}
