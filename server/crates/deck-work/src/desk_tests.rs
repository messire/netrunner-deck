use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};

use super::*;
use crate::effects::{Effect, Kind, State};
use crate::fake::MemoryTasks;
use crate::files::FileTasks;
use deck_constructs::ledger::Query;

const NOW: u64 = 1_800_000_000_000;
const ID: &str = "5b2f7c1e-0000-4000-8000-0000000000aa";

struct Dir(PathBuf);
impl Drop for Dir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}
fn dir() -> Dir {
    Dir(std::env::temp_dir().join(format!("deck-desk-{}", deck_constructs::runs::random())))
}

fn desk<'a>(tasks: &'a dyn Tasks, ledger: Option<&'a Ledger>) -> Desk<'a> {
    Desk {
        tasks,
        ledger,
        secrets: Vec::new(),
        now: NOW,
    }
}

fn wish(id: &str) -> Open {
    Open {
        id: Some(id.into()),
        title: "Login page".into(),
        goal: "A user signs in".into(),
        cwd: Some("/work/acme".into()),
        ..Default::default()
    }
}

/// The chat in this pane, which was there before the task.
fn chat(pane: &str) -> (By, Attempt) {
    let by = By {
        pane: Some(pane.into()),
        mark: None,
    };
    let attempt = Attempt {
        pane: pane.into(),
        session: "s-1".into(),
        provider: "claude".into(),
        ..Default::default()
    };
    (by, attempt)
}

/// The program of the task's attempt, by its mark.
fn worker(t: &Task) -> By {
    let a = t.attempt.as_ref().unwrap();
    By {
        pane: Some(a.pane.clone()),
        mark: Some(crate::task::mark(Path::new("/data"), &t.id, a.n, &a.token)),
    }
}

fn user() -> By {
    By::default()
}

fn on(provider: &str) -> Start {
    Start {
        choice: Choice {
            provider: provider.into(),
            ..Default::default()
        },
        pane: "w1:p2".into(),
        session: format!("s-{provider}"),
        why: "the limit".into(),
        ..Default::default()
    }
}

/// A disk that goes away after so many writes: before the write, or after it
/// and before anything else is done.
struct Dies<'a> {
    disk: &'a FileTasks,
    left: AtomicU32,
    after: bool,
}

impl Tasks for Dies<'_> {
    fn all(&self) -> Result<Vec<Task>, StoreError> {
        self.disk.all()
    }
    fn get(&self, id: &str) -> Result<Task, StoreError> {
        self.disk.get(id)
    }
    fn put(&self, task: &Task) -> Result<Task, StoreError> {
        let left = self.left.load(Ordering::Relaxed);
        self.left.store(left.saturating_sub(1), Ordering::Relaxed);
        if left == 1 && self.after {
            self.disk.put(task)?;
        }
        if left <= 1 {
            return Err(StoreError::Disk("the server is gone".into()));
        }
        self.disk.put(task)
    }
}

/// A task with a step that changes hands once and ends. Every part of it looks
/// first where it stands, as whoever goes on after a crash does.
fn story(d: &Desk) -> Result<(), Refused> {
    let (by, chat) = chat("w1:p1");
    let o = Open {
        here: true,
        ..wish(ID)
    };
    let main = d.open(&o, &by, Some(chat), None, None)?;
    if main.at == At::Done {
        return Ok(());
    }
    // The step is opened by whoever is above: here by the attempt itself.
    let step = format!("{ID}/build");
    if d.tasks.get(&step).is_err() {
        d.open(&wish("build"), &by, None, None, None)?;
    }
    loop {
        let t = d.get(&step)?;
        let n = t.attempt.as_ref().map_or(0, |a| a.n);
        match t.at {
            At::Done => break,
            At::Queued | At::Interrupted => {
                let next = if n == 0 { "claude" } else { "demo" };
                drop(d.begin(&step, t.rev, &on(next), &Left::Gone)?);
            }
            At::Starting => drop(d.up(&step, n)?),
            At::Running if n == 1 => {
                let note = Note {
                    id: step.clone(),
                    kind: "next".into(),
                    text: "the tests".into(),
                };
                d.note(&note, &json!(note), &worker(&t))?;
                d.cut(&step, n, "the limit", None)?;
            }
            _ => drop(d.done(&step, None, "it is built", &worker(&t))?),
        }
    }
    d.done(ID, None, "the page is there", &user())?;
    Ok(())
}

#[test]
fn a_server_that_dies_at_any_write_goes_on_and_ends_the_same() {
    let mut writes = 0;
    for after in [false, true] {
        for at in 1.. {
            let dir = dir();
            let open = || FileTasks::open(dir.0.join("tasks")).unwrap();
            let ledger = Ledger::open(dir.0.join("ledger"));
            let disk = open();
            let dies = Dies {
                disk: &disk,
                left: at.into(),
                after,
            };
            let through = story(&desk(&dies, Some(&ledger))).is_ok();
            drop(ledger);
            // The next server.
            let (disk, ledger) = (open(), Ledger::open(dir.0.join("ledger")));
            let d = desk(&disk, Some(&ledger));
            d.loaded(|_| Some(false)).unwrap();
            for t in disk.all().unwrap() {
                assert_ne!(t.at, At::Starting, "{after} {at}");
                for r in history(&t) {
                    assert!(ledger.has(r.op.as_deref().unwrap()), "{after} {at}: {r:?}");
                }
                if let Some(up) = &t.parent {
                    assert_eq!(disk.get(up).unwrap().children, std::slice::from_ref(&t.id));
                }
            }
            // The chat's own program is another matter: here it is up again.
            if let Ok(mut main) = disk.get(ID) {
                if main.at == At::Interrupted {
                    main.attempt.as_mut().unwrap().ended_ms = None;
                    d.goes_on(&mut main);
                    disk.put(&main).unwrap();
                }
            }
            story(&d).unwrap_or_else(|e| panic!("{after} {at}: {e:?}"));
            let step = disk.get(&format!("{ID}/build")).unwrap();
            assert_eq!(step.at, At::Done);
            assert!(!step.switches.is_empty(), "{after} {at}");
            let q = Query {
                kind: Some("result".into()),
                limit: 9,
                ..Default::default()
            };
            assert_eq!(ledger.search(&q).unwrap().0.len(), 2, "each result once");
            if through {
                writes = writes.max(at);
                break;
            }
        }
    }
    assert!(writes > 8, "{writes}");
}

#[test]
fn a_late_attempt_changes_nothing_and_is_noted() {
    let (tasks, dir) = (MemoryTasks::default(), dir());
    let ledger = Ledger::open(dir.0.clone());
    let d = desk(&tasks, Some(&ledger));
    let t = d.open(&wish(ID), &user(), None, None, None).unwrap();
    assert_eq!(t.at, At::Queued);
    let t = d.begin(ID, t.rev, &on("claude"), &Left::Gone).unwrap();
    let old = worker(&t);
    d.up(ID, 1).unwrap();
    d.cut(ID, 1, "the limit", None).unwrap();
    let t = d.get(ID).unwrap();
    // As long as something of it runs, or may run, nobody else begins.
    for left in [Left::Runs(1), Left::CannotTell("no sign".into())] {
        let rev = d.get(ID).unwrap().rev;
        assert_eq!(
            d.begin(ID, rev, &on("demo"), &left).unwrap_err().0,
            "not_ready"
        );
        let held = d.get(ID).unwrap();
        assert_eq!((held.at, held.wait.unwrap().on), (At::Held, On::Tree));
    }
    assert_eq!(
        d.begin(ID, t.rev, &on("demo"), &Left::Gone).unwrap_err().0,
        "conflict"
    );
    let t = d
        .begin(ID, d.get(ID).unwrap().rev, &on("demo"), &Left::Gone)
        .unwrap();
    d.up(ID, 2).unwrap();
    assert_eq!((t.attempt.as_ref().unwrap().n, t.switches.len()), (2, 1));
    let before = d.get(ID).unwrap();
    assert_eq!(
        d.done(ID, None, "I am through", &old).unwrap_err().0,
        "late"
    );
    assert_eq!(d.cancel(ID, None, &old).unwrap_err().0, "late");
    assert_eq!(d.get(ID).unwrap(), before);
    // The late end of the old program ends nothing of the new one.
    d.cut(ID, 1, "exit 1", None).unwrap();
    assert_eq!(d.get(ID).unwrap(), before);
    let late = Query {
        action: Some("late".into()),
        limit: 9,
        ..Default::default()
    };
    let (late, _) = ledger.search(&late).unwrap();
    assert_eq!(late.len(), 2);
    assert_eq!(late[1].text, "I am through");
    assert_eq!(late[1].run, Some(format!("{ID}/a1")));
    d.done(ID, None, "it is there", &worker(&t)).unwrap();
}

#[test]
fn only_the_user_the_worker_and_who_is_above_change_a_task() {
    let tasks = MemoryTasks::default();
    let d = desk(&tasks, None);
    let (main, first) = chat("w1:p1");
    let o = Open {
        here: true,
        limits: crate::task::Limits {
            attempts: Some(2),
            ..Default::default()
        },
        class: Some(Class::Internal),
        ..wish(ID)
    };
    let t = d.open(&o, &main, Some(first.clone()), None, None).unwrap();
    assert_eq!(t.at, At::Running);
    // Said twice: the same one. Another one in the same session: not here.
    assert_eq!(
        d.open(&o, &main, Some(first.clone()), None, None)
            .unwrap()
            .id,
        ID
    );
    // A step is within its task, whatever it asks for.
    let more = Open {
        id: None,
        limits: crate::task::Limits {
            attempts: Some(9),
            minutes: Some(5),
            ..Default::default()
        },
        class: Some(Class::Public),
        cwd: None,
        ..wish("")
    };
    let step = d.open(&more, &main, None, None, None).unwrap();
    assert_eq!(step.id, format!("{ID}/s1"));
    assert_eq!(
        (step.limits.attempts, step.limits.minutes),
        (Some(2), Some(5))
    );
    assert_eq!(
        (step.class, step.cwd.as_str()),
        (Some(Class::Internal), "/work/acme")
    );
    let strict = d
        .open(&wish("b"), &main, None, Some(Class::Private), None)
        .unwrap();
    assert_eq!(strict.class, Some(Class::Private));
    let other = chat("w9:p9").0;
    assert_eq!(
        d.done(&step.id, None, "x", &other).unwrap_err().0,
        "not_yours"
    );
    let bot = By {
        pane: None,
        mark: Some(format!("/r/constructs:bot-1:r1:{};", "a".repeat(32))),
    };
    assert_eq!(d.cancel(ID, None, &bot).unwrap_err().0, "not_yours");
    // Not over while a step is not.
    assert_eq!(d.done(ID, None, "x", &main).unwrap_err().0, "not_ready");
    let step = d
        .begin(&step.id, step.rev, &on("claude"), &Left::Gone)
        .unwrap();
    // Who works on a step has nothing to say above it.
    assert_eq!(
        d.done(ID, None, "x", &worker(&step)).unwrap_err().0,
        "not_yours"
    );
    d.done(&step.id, None, "built", &main).unwrap();
    assert_eq!(
        d.done(&step.id, None, "x", &main).unwrap_err().0,
        "not_open"
    );
    let gone = d.cancel(ID, None, &user()).unwrap();
    let gone: Vec<_> = gone.iter().map(|t| (t.id.as_str(), t.at)).collect();
    let b = format!("{ID}/b");
    assert_eq!(gone, [(ID, At::Cancelled), (b.as_str(), At::Cancelled)]);
    for bad in ["../x", "a/b", "", "x_y"] {
        let r = d.open(&wish(bad), &user(), None, None, None);
        assert_eq!(r.unwrap_err().0, "invalid_params", "{bad}");
    }
}

#[test]
fn a_task_that_is_given_up_takes_its_steps_along_wherever_the_server_dies() {
    for after in [false, true] {
        for at in 1..=3 {
            let dir = dir();
            let disk = FileTasks::open(dir.0.clone()).unwrap();
            let d = desk(&disk, None);
            let (by, first) = chat("w1:p1");
            d.open(&wish(ID), &by, Some(first), None, None).unwrap();
            for step in ["a", "b"] {
                d.open(&wish(step), &by, None, None, None).unwrap();
            }
            let dies = Dies {
                disk: &disk,
                left: at.into(),
                after,
            };
            assert!(desk(&dies, None).cancel(ID, None, &user()).is_err());
            // The next server: said again, unless it was done.
            let disk = FileTasks::open(dir.0.clone()).unwrap();
            let d = desk(&disk, None);
            if disk.get(ID).unwrap().at != At::Cancelled {
                assert_eq!(d.cancel(ID, None, &user()).unwrap()[0].id, ID);
            }
            for t in disk.all().unwrap() {
                assert_eq!(t.at, At::Cancelled, "{after} {at}: {}", t.id);
            }
        }
    }
}

#[test]
fn who_is_late_begins_nothing_of_its_own() {
    let tasks = MemoryTasks::default();
    let d = desk(&tasks, None);
    let mut o = wish(ID);
    o.class = Some(Class::Private);
    let t = d.open(&o, &user(), None, None, None).unwrap();
    let t = d.begin(ID, t.rev, &on("claude"), &Left::Gone).unwrap();
    let old = worker(&t);
    d.up(ID, 1).unwrap();
    let step = d.open(&wish("a"), &old, None, None, None).unwrap();
    assert_eq!(step.class, Some(Class::Private));
    d.cut(ID, 1, "the limit", None).unwrap();
    for id in [None, Some("b")] {
        let o = Open {
            id: id.map(Into::into),
            ..wish("")
        };
        assert_eq!(d.open(&o, &old, None, None, None).unwrap_err().0, "late");
    }
    assert_eq!(tasks.all().unwrap().len(), 2);
}

/// The step is written, and then its parent is not.
#[test]
fn a_step_its_parent_does_not_know_of_is_no_other_step_and_is_found_again() {
    let dir = dir();
    let disk = FileTasks::open(dir.0.clone()).unwrap();
    let (by, first) = chat("w1:p1");
    let d = desk(&disk, None);
    d.open(&wish(ID), &by, Some(first), None, None).unwrap();
    let step = |id: Option<&str>, goal: &str| Open {
        id: id.map(Into::into),
        goal: goal.into(),
        ..wish("")
    };
    for id in [None, Some("build")] {
        let dies = Dies {
            disk: &disk,
            left: 2.into(),
            after: false,
        };
        let r = desk(&dies, None).open(&step(id, "one"), &by, None, None, None);
        assert_eq!(r.unwrap_err().0, "disk");
    }
    let two = d.open(&step(None, "two"), &by, None, None, None).unwrap();
    assert_eq!((two.id, two.goal), (format!("{ID}/s2"), "two".into()));
    let build = step(Some("build"), "one");
    d.open(&build, &by, None, None, None).unwrap();
    let children = disk.get(ID).unwrap().children;
    assert_eq!(children, [format!("{ID}/s2"), format!("{ID}/build")]);
}

/// A step's file that cannot be read is no step that is over.
struct Broken<'a>(&'a MemoryTasks);
impl Tasks for Broken<'_> {
    fn all(&self) -> Result<Vec<Task>, StoreError> {
        self.0.all()
    }
    fn get(&self, id: &str) -> Result<Task, StoreError> {
        if id.ends_with("/bad") {
            return Err(StoreError::Disk("half a file".into()));
        }
        self.0.get(id)
    }
    fn put(&self, task: &Task) -> Result<Task, StoreError> {
        self.0.put(task)
    }
}

#[test]
fn a_task_is_not_done_while_a_step_cannot_be_read() {
    let tasks = MemoryTasks::default();
    let d = desk(&tasks, None);
    let mut t = d.open(&wish(ID), &user(), None, None, None).unwrap();
    t.children = vec![format!("{ID}/bad")];
    d.put(&t).unwrap();
    let broken = Broken(&tasks);
    let r = desk(&broken, None).done(ID, None, "x", &user());
    assert_eq!(r.unwrap_err().0, "disk");
    // One that is not there at all does not hold it up.
    d.done(ID, None, "x", &user()).unwrap();
}

#[test]
fn an_effect_without_a_clear_end_holds_up_the_end_until_somebody_looked() {
    let tasks = MemoryTasks::default();
    let d = desk(&tasks, None);
    let (by, first) = chat("w1:p1");
    let mut t = d.open(&wish(ID), &by, Some(first), None, None).unwrap();
    t.effects.push(Effect {
        id: "E1".into(),
        kind: Kind::Pr,
        state: State::Unknown,
        ..Default::default()
    });
    t.effects_open.push("E1".into());
    d.held(&mut t, On::Effect, "E1".into());
    d.put(&t).unwrap();
    assert_eq!(d.done(ID, None, "x", &by).unwrap_err().0, "not_ready");
    let mut said = EffectSaid {
        id: ID.into(),
        effect: "E1".into(),
        done: true,
        proof: " ".into(),
    };
    assert_eq!(d.effect(&said, &by).unwrap_err().0, "invalid_params");
    said.proof = "acme/app#12 is open".into();
    let t = d.effect(&said, &by).unwrap();
    assert_eq!((t.at, t.effects[0].state), (At::Running, State::Done));
    assert_eq!(d.effect(&said, &by).unwrap_err().0, "not_open");
    d.done(ID, Some(t.rev), "it is there", &by).unwrap();
}

#[test]
fn a_task_has_no_more_attempts_than_it_may() {
    let tasks = MemoryTasks::default();
    let d = desk(&tasks, None);
    let mut o = wish(ID);
    o.limits.attempts = Some(1);
    let t = d.open(&o, &user(), None, None, None).unwrap();
    d.begin(ID, t.rev, &on("claude"), &Left::Gone).unwrap();
    let t = d.cut(ID, 1, "it broke", None).unwrap();
    assert_eq!(
        d.begin(ID, t.rev, &on("claude"), &Left::Gone)
            .unwrap_err()
            .0,
        "not_ready"
    );
    let t = d.get(ID).unwrap();
    assert_eq!((t.at, t.wait.unwrap().on), (At::Held, On::Limit));
}

#[test]
fn a_full_disk_changes_nothing() {
    let tasks = MemoryTasks::default();
    let d = desk(&tasks, None);
    let t = d.open(&wish(ID), &user(), None, None, None).unwrap();
    tasks.full.store(true, Ordering::Relaxed);
    assert_eq!(
        d.begin(ID, t.rev, &on("claude"), &Left::Gone)
            .unwrap_err()
            .0,
        "disk"
    );
    assert_eq!(d.get(ID).unwrap(), t);
}

#[test]
fn ids_made_here_are_uuids() {
    let id = uuid();
    let parts: Vec<usize> = id.split('-').map(str::len).collect();
    assert_eq!(parts, [8, 4, 4, 4, 12], "{id}");
    assert_ne!(uuid(), id);
}

/// A task whose first attempt began something outside, up to `at`.
fn begun(tasks: &MemoryTasks, up: bool) -> Task {
    let d = desk(tasks, None);
    let t = d.open(&wish("a"), &user(), None, None, None).unwrap();
    let t = d.begin(&t.id, t.rev, &on("claude"), &Left::Gone).unwrap();
    match up {
        true => d.up(&t.id, 1).unwrap(),
        false => t,
    }
}

#[test]
fn a_new_server_leaves_a_running_attempt_to_its_host_and_cuts_it_only_later() {
    let tasks = MemoryTasks::default();
    let t = begun(&tasks, true);
    let d = desk(&tasks, None);
    // Its host is about to start the program again.
    assert!(d.loaded(|_| there(&Left::Gone, false)).unwrap().is_empty());
    assert_eq!(d.get(&t.id).unwrap(), t);
    assert!(d
        .loaded(|_| there(&Left::Runs(1), false))
        .unwrap()
        .is_empty());
    assert_eq!(d.get(&t.id).unwrap(), t);
    // What cannot be told is never "gone".
    let unknown = Left::CannotTell("x".into());
    d.loaded(|_| there(&unknown, true)).unwrap();
    assert_eq!(d.get(&t.id).unwrap(), t);
    d.loaded(|_| there(&Left::Gone, true)).unwrap();
    let cut = d.get(&t.id).unwrap();
    assert_eq!(cut.at, At::Interrupted);
    assert!(cut.attempt.unwrap().ended_ms.is_some());
}

#[test]
fn a_program_that_was_never_told_its_task_is_told_by_the_next_server() {
    let tasks = MemoryTasks::default();
    let t = begun(&tasks, false);
    let d = desk(&tasks, None);
    // Also when this server dies before it said so.
    for _ in 0..2 {
        let untold = d.loaded(|_| there(&Left::Runs(1), false)).unwrap();
        assert_eq!(untold, std::slice::from_ref(&t));
    }
    d.up(&t.id, 1).unwrap();
    assert!(d
        .loaded(|_| there(&Left::Runs(1), true))
        .unwrap()
        .is_empty());
    assert_eq!(d.get(&t.id).unwrap().at, At::Running);
}

#[test]
fn what_a_cut_attempt_began_outside_waits_for_a_look() {
    let tasks = MemoryTasks::default();
    let mut t = begun(&tasks, true);
    t.effects.push(effects::Effect {
        id: "E1".into(),
        state: effects::State::Begun,
        attempt: attempt_id(&t.id, 1),
        ..Default::default()
    });
    t.effects_open.push("E1".into());
    tasks.put(&t).unwrap();
    let d = desk(&tasks, None);
    let t = d.cut(&t.id, 1, "the limit", None).unwrap();
    assert_eq!(t.effects[0].state, effects::State::Unknown);
    let said = EffectSaid {
        id: t.id.clone(),
        effect: "E1".into(),
        done: true,
        proof: "it is there".into(),
    };
    let t = d.effect(&said, &user()).unwrap();
    assert_eq!(t.effects[0].state, effects::State::Done);
    assert_eq!(t.effects[0].proof.as_deref(), Some("it is there"));
    assert!(t.effects_open.is_empty());
}

#[test]
fn a_kit_is_noted_when_its_program_takes_it_and_once() {
    let tasks = MemoryTasks::default();
    let t = begun(&tasks, true);
    let d = desk(&tasks, None);
    assert_eq!(d.get(&t.id).unwrap().attempt.unwrap().kit, None);
    let given = d.given(&t.id, 1, "h").unwrap();
    assert_eq!(given.attempt.as_ref().unwrap().kit.as_deref(), Some("h"));
    assert_eq!(d.given(&t.id, 1, "h").unwrap().rev, given.rev);
    // Not that of an attempt that is not the one of now.
    assert_eq!(d.given(&t.id, 2, "x").unwrap(), given);
}
