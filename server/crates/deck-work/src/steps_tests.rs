use std::cell::RefCell;
use std::path::PathBuf;

use super::*;
use crate::desk::Start;
use crate::fake::MemoryTasks;
use crate::plan::ReviewOf;
use crate::policy::Decision;
use crate::route::{route, Billing, Candidate, Choice, Limit};
use crate::task::{Attempt, Open, RoleRef, Tasks};
use crate::tree::Left;
use crate::wait::Rests;
use deck_constructs::ledger::Ledger;
use deck_constructs::turn::FakeRoom;

const NOW: u64 = 1_800_000_000_000;
const MIN: u64 = 60_000;
const ID: &str = "t";

struct Dir(PathBuf);
impl Drop for Dir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}
fn dir() -> Dir {
    let d = std::env::temp_dir().join(format!("deck-steps-{}", deck_constructs::runs::random()));
    std::fs::create_dir_all(&d).unwrap();
    Dir(d)
}

/// One provider with room; what each task spent, and how long it is quiet.
#[derive(Default)]
struct One {
    spent: RefCell<HashMap<String, u64>>,
    quiet: RefCell<HashMap<String, u64>>,
}
impl Node for One {
    fn ways(&self, _: &Task) -> Vec<Candidate> {
        vec![Candidate {
            choice: Choice {
                provider: "claude".into(),
                ..Default::default()
            },
            signed_in: true,
            billing: Billing::Confirmed,
            limit: Limit::HasRoom,
            can: Default::default(),
            context: None,
            images: false,
            policy: Decision::ALLOWED,
            running: 0,
            rest_until_ms: None,
        }]
    }
    fn role(&self, _: &Task) -> Result<Option<(RoleRef, Vec<String>)>, String> {
        Ok(None)
    }
    fn order(&self) -> Vec<String> {
        Vec::new()
    }
    fn left(&self, _: &Task) -> Left {
        Left::Gone
    }
    fn pane(&self, task: &Task) -> Result<String, String> {
        Ok(format!("pane of {}", task.id))
    }
    fn spent(&self, task: &Task) -> u64 {
        self.spent.borrow().get(&task.id).copied().unwrap_or(0)
    }
    fn quiet_ms(&self, task: &Task) -> Option<u64> {
        self.quiet.borrow().get(&task.id).copied()
    }
}

struct Here {
    tasks: MemoryTasks,
    ledger: Ledger,
    room: FakeRoom,
    node: One,
    dir: Dir,
}

impl Here {
    /// MAIN works on `t`, a chat that was there before.
    fn new(limits: Limits) -> Here {
        let dir = dir();
        let h = Here {
            tasks: MemoryTasks::default(),
            ledger: Ledger::open(dir.0.join("ledger")),
            room: FakeRoom::of(9),
            node: One::default(),
            dir,
        };
        let o = Open {
            id: Some(ID.into()),
            goal: "A user signs in".into(),
            cwd: Some("/w".into()),
            here: true,
            limits,
            ..Default::default()
        };
        let chat = Attempt {
            pane: "w1:p1".into(),
            provider: "claude".into(),
            ..Default::default()
        };
        h.desk(NOW)
            .open(&o, &main(), Some(chat), None, None)
            .unwrap();
        h
    }
    fn desk(&self, now: u64) -> Desk<'_> {
        Desk {
            tasks: &self.tasks,
            ledger: Some(&self.ledger),
            secrets: Vec::new(),
            now,
        }
    }
    fn plan(&self, now: u64, plan: Plan) -> Result<Task, Refused> {
        let rev = self.tasks.get(ID).unwrap().rev;
        self.desk(now).plan(ID, rev, plan, &main(), &|_| Ok(()))
    }
    /// One look: which began, and which are to be ended.
    fn turn(&self, now: u64) -> (Vec<String>, Vec<String>) {
        let mut rests = Rests::open(&self.dir.0.join("rests.json"));
        let d = self.desk(now);
        let t = d.turn(&self.room, &self.node, route, &mut rests, false);
        assert_eq!(t.error, None);
        let own = |t: &Task| t.id.strip_prefix("t/").unwrap().to_string();
        for b in &t.begun {
            d.up(&b.id, b.attempt.as_ref().unwrap().n).unwrap();
        }
        (
            t.begun.iter().map(own).collect(),
            t.ended.iter().map(own).collect(),
        )
    }
    fn done(&self, now: u64, step: &str) {
        let id = format!("{ID}/{step}");
        self.desk(now)
            .done(&id, None, "it is there", &main())
            .unwrap();
    }
    fn step(&self, id: &str) -> Task {
        self.tasks.get(&format!("{ID}/{id}")).unwrap()
    }
}

fn main() -> By {
    By {
        pane: Some("w1:p1".into()),
        mark: None,
    }
}

fn step(id: &str, after: &[&str]) -> Step {
    Step {
        id: id.into(),
        task: format!("do {id}"),
        after: after.iter().map(|a| a.to_string()).collect(),
        ..Default::default()
    }
}
fn of(steps: Vec<Step>) -> Plan {
    Plan {
        steps,
        ..Default::default()
    }
}
fn words(all: &[&str]) -> Vec<String> {
    all.iter().map(|w| w.to_string()).collect()
}

#[test]
fn a_diamond_goes_in_its_order_and_both_sides_at_once() {
    let h = Here::new(Limits::default());
    let plan = of(vec![
        step("end", &["left", "right"]),
        step("left", &["start"]),
        step("right", &["start"]),
        step("start", &[]),
    ]);
    let t = h.plan(NOW, plan).unwrap();
    assert_eq!(t.children.len(), 4);
    let wait = h.step("end").wait.unwrap();
    assert_eq!(
        (wait.on, &*wait.what),
        (On::Steps, "it comes after left, right")
    );
    assert_eq!(h.turn(NOW).0, words(&["start"]));
    assert!(h.turn(NOW + 1).0.is_empty());
    h.done(NOW + 2, "start");
    assert_eq!(h.turn(NOW + 3).0, words(&["left", "right"]));
    h.done(NOW + 4, "left");
    assert!(h.turn(NOW + 5).0.is_empty());
    h.done(NOW + 6, "right");
    assert_eq!(h.turn(NOW + 7).0, words(&["end"]));
    // Not over before the last step is.
    let d = h.desk(NOW + 8);
    assert_eq!(d.done(ID, None, "x", &main()).unwrap_err().0, "not_ready");
    h.done(NOW + 9, "end");
    d.done(ID, None, "a user signs in", &main()).unwrap();
}

#[test]
fn all_that_is_wrong_with_a_plan_is_said_at_once_and_nothing_of_it_is_there() {
    let h = Here::new(Limits {
        minutes: Some(60),
        ..Default::default()
    });
    let review = |of: &str| {
        Some(ReviewOf {
            of: of.into(),
            required: true,
        })
    };
    let plan = Plan {
        steps: vec![
            step("a", &["c"]),
            step("b", &["a"]),
            step("c", &["b"]),
            step("d", &["nowhere"]),
            step("a1", &[]),
            step("e", &[]),
            step("e", &[]),
            Step {
                review: review("own"),
                ..step("own", &[])
            },
            Step {
                review: review("e"),
                writes: true,
                role: Some("nobody".into()),
                task: " ".into(),
                ..step("look", &[])
            },
        ],
        limits: Limits {
            minutes: Some(61),
            workers: Some(0),
            ..Default::default()
        },
    };
    let rev = h.tasks.get(ID).unwrap().rev;
    let d = h.desk(NOW);
    let role = |r: &str| Err(format!("there is no role {r}"));
    let (code, why) = d.plan(ID, rev, plan, &main(), &role).unwrap_err();
    assert_eq!(code, "invalid_params");
    for part in [
        "each waits for another: a, b, c, own",
        "d: it comes after nowhere",
        "a1: a step's id",
        "e: there are two",
        "own: nobody reviews their own work",
        "look: a review changes no files",
        "look: there is no role nobody",
        "look: `task` is missing",
        "minutes: the task has 60, the plan wants 61",
        "workers: 0",
    ] {
        assert!(why.contains(part), "{part} in\n{why}");
    }
    assert_eq!(h.tasks.all().unwrap().len(), 1);
    assert_eq!(h.tasks.get(ID).unwrap().rev, rev);
    // Another session's plan is none.
    let other = By {
        pane: Some("w9:p9".into()),
        mark: None,
    };
    let r = d.plan(ID, rev, of(vec![step("a", &[])]), &other, &|_| Ok(()));
    assert_eq!(r.unwrap_err().0, "not_yours");
}

#[test]
fn no_more_work_at_once_than_the_plan_says_and_readers_share_a_folder() {
    let h = Here::new(Limits::default());
    let writes = |id: &str| Step {
        writes: true,
        ..step(id, &[])
    };
    let mut plan = of(vec![step("a", &[]), step("b", &[]), step("c", &[])]);
    plan.limits.workers = Some(2);
    h.plan(NOW, plan).unwrap();
    assert_eq!(h.turn(NOW).0, words(&["a", "b"]));
    assert_eq!(h.step("c").wait.unwrap().on, On::Room);
    h.done(NOW, "a");
    assert_eq!(h.turn(NOW + 1).0, words(&["c"]));

    let h = Here::new(Limits::default());
    h.plan(NOW, of(vec![writes("a"), writes("b"), step("c", &[])]))
        .unwrap();
    assert_eq!(h.turn(NOW).0, words(&["a", "c"]));
}

#[test]
fn what_has_spent_its_part_is_held_until_there_is_more() {
    let h = Here::new(Limits {
        tokens: Some(1000),
        ..Default::default()
    });
    let mut plan = of(vec![step("a", &[]), step("b", &["a"]), step("c", &[])]);
    plan.limits.tokens = Some(100);
    plan.limits.minutes = Some(30);
    h.plan(NOW, plan.clone()).unwrap();
    assert_eq!(h.turn(NOW).0, words(&["a", "c"]));
    h.node.spent.borrow_mut().insert("t/a".into(), 60);
    assert!(h.turn(NOW + MIN).1.is_empty());
    h.node.spent.borrow_mut().insert("t/c".into(), 40);
    let (begun, ended) = h.turn(NOW + 2 * MIN);
    assert_eq!((begun.len(), ended), (0, words(&["a", "c"])));
    for id in ["a", "b", "c"] {
        let t = h.step(id);
        assert_eq!((t.at, t.wait.unwrap().on), (At::Held, On::Limit), "{id}");
    }
    // The chat itself is the user's and goes on: it may ask for more.
    assert_eq!(h.tasks.get(ID).unwrap().at, At::Running);
    assert!(h.turn(NOW + 3 * MIN).0.is_empty());
    plan.limits.tokens = Some(2000);
    assert_eq!(
        h.plan(NOW + 4 * MIN, plan.clone()).unwrap_err().0,
        "invalid_params"
    );
    plan.limits.tokens = Some(900);
    h.plan(NOW + 4 * MIN, plan).unwrap();
    // `b` waits for `a` as before.
    assert_eq!(h.turn(NOW + 4 * MIN).0, words(&["a", "c"]));
    // Two minutes each so far; thirteen more are thirty.
    assert!(h.turn(NOW + 16 * MIN).1.is_empty());
    assert_eq!(h.turn(NOW + 17 * MIN).1.len(), 2);
}

#[test]
fn a_step_that_stands_still_ends_and_its_owner_is_told_once() {
    let h = Here::new(Limits::default());
    h.plan(NOW, of(vec![step("a", &[]), step("b", &["a"])]))
        .unwrap();
    h.turn(NOW);
    h.node.quiet.borrow_mut().insert("t/a".into(), STALL_MS - 1);
    assert!(h.turn(NOW + 1).1.is_empty());
    h.node.quiet.borrow_mut().insert("t/a".into(), STALL_MS);
    let later = NOW + STALL_MS;
    assert_eq!(h.turn(later).1, words(&["a"]));
    let a = h.step("a");
    assert_eq!(a.at, At::Failed);
    let d = h.desk(later);
    let told = d.to_tell().unwrap();
    assert_eq!(told.len(), 1);
    assert_eq!((&*told[0].to, &*told[0].step), ("w1:p1", "t/a"));
    assert!(told[0].what.contains("Another way is needed"));
    d.was_told(&told[0]);
    assert!(d.to_tell().unwrap().is_empty());
    // It is told, not mended.
    assert!(h.turn(later + 60 * MIN).0.is_empty());
    assert!(h.step("b").wait.unwrap().what.contains("a is failed"));
    // Its owner lets it try once more.
    h.node.quiet.borrow_mut().clear();
    let over = crate::task::Handover {
        id: "t/a".into(),
        rev: a.rev,
        to: None,
        why: "try the other tool".into(),
    };
    d.handover(&over, &main()).unwrap();
    assert_eq!(h.turn(later + 61 * MIN).0, words(&["a"]));
}

#[test]
fn another_plan_changes_only_what_has_not_begun() {
    let h = Here::new(Limits::default());
    h.plan(
        NOW,
        of(vec![step("a", &[]), step("b", &["a"]), step("c", &["a"])]),
    )
    .unwrap();
    h.turn(NOW);
    let changed = |id: &str, after: &[&str]| Step {
        task: format!("do {id} otherwise"),
        ..step(id, after)
    };
    let why = |plan| h.plan(NOW, plan).unwrap_err().1;
    let begun = why(of(vec![
        changed("a", &[]),
        step("b", &["a"]),
        step("c", &["a"]),
    ]));
    assert!(begun.contains("a: it has begun already"), "{begun}");
    let left = why(of(vec![step("a", &[]), step("b", &["a"])]));
    assert!(left.contains("c: it is open"), "{left}");
    h.desk(NOW).cancel("t/c", None, &main()).unwrap();
    h.plan(
        NOW,
        of(vec![step("a", &[]), changed("b", &["a"]), step("d", &[])]),
    )
    .unwrap();
    assert_eq!(h.step("b").goal, "do b otherwise");
    assert_eq!(h.turn(NOW).0, words(&["d"]));
}

#[test]
fn a_plan_cut_by_the_end_of_the_server_is_whole_at_the_next_look() {
    let h = Here::new(Limits::default());
    let mut t = h.tasks.get(ID).unwrap();
    // As `plan` leaves it when the server goes after its first write.
    t.plan = Some(of(vec![step("a", &[]), step("b", &["a"])]));
    t.children = vec!["t/a".into(), "t/b".into()];
    h.tasks.put(&t).unwrap();
    let d = h.desk(NOW);
    assert_eq!(d.done(ID, None, "x", &main()).unwrap_err().0, "not_ready");
    d.cancel("t/a", None, &main()).unwrap();
    let d = h.desk(NOW);
    let begin = |id: &str| {
        let t = h.tasks.get(id).unwrap();
        d.begin(id, t.rev, &Start::default(), &Left::Gone)
    };
    assert!(begin("t/a").is_err());
    assert!(h.turn(NOW).0.is_empty());
    assert!(h.step("b").wait.unwrap().what.contains("a is cancelled"));
}

#[test]
fn a_step_that_is_held_again_and_again_is_told_once_an_attempt() {
    let h = Here::new(Limits::default());
    h.plan(NOW, of(vec![step("a", &[])])).unwrap();
    h.turn(NOW);
    let held = |n: u32, at: u64| {
        let mut t = h.step("a");
        t.attempt.as_mut().unwrap().n = n;
        t.moved_ms = at;
        h.desk(at).held(&mut t, On::Tree, format!("looked at {at}"));
        t.moved_ms = at;
        h.tasks.put(&t).unwrap();
        let d = h.desk(at);
        let told = d.to_tell().unwrap();
        told.iter().for_each(|t| d.was_told(t));
        told.len()
    };
    assert_eq!(held(1, NOW), 1);
    assert_eq!((held(1, NOW + MIN), held(1, NOW + 2 * MIN)), (0, 0));
    assert_eq!(held(2, NOW + 3 * MIN), 1);
}

/// `build`, and `check` that must say yes to it. (Put there by hand: a plan
/// with a review asks for a repository.)
fn reviewed(h: &Here, limits: Limits) {
    let check = Step {
        review: Some(crate::plan::ReviewOf {
            of: "build".into(),
            required: true,
        }),
        ..step("check", &[])
    };
    let mut t = h.tasks.get(ID).unwrap();
    t.plan = Some(Plan {
        limits,
        ..of(vec![step("build", &[]), check])
    });
    t.children = vec!["t/build".into(), "t/check".into()];
    h.tasks.put(&t).unwrap();
    assert_eq!(h.turn(NOW).0, words(&["build"]));
    h.done(NOW, "build");
}

#[test]
fn a_reviewer_that_is_given_up_leaves_the_word_to_the_owner() {
    let h = Here::new(Limits::default());
    reviewed(&h, Limits::default());
    assert_eq!(h.turn(NOW + 1).0, words(&["check"]));
    assert_eq!(h.step("build").at, At::Waiting);
    h.desk(NOW + 2).cancel("t/check", None, &main()).unwrap();
    h.turn(NOW + 3);
    let build = h.step("build");
    assert_eq!((build.at, build.wait.unwrap().on), (At::Held, On::User));
    let told = h.desk(NOW + 3).to_tell().unwrap();
    assert!(told.iter().any(|t| t.step == "t/build"), "{told:?}");
    h.done(NOW + 4, "build");
    assert_eq!(h.step("build").at, At::Done);
}

#[test]
fn no_more_rounds_of_a_review_than_the_plan_may_spend() {
    let h = Here::new(Limits::default());
    let tokens = Some(100);
    reviewed(
        &h,
        Limits {
            tokens,
            ..Default::default()
        },
    );
    h.node.spent.borrow_mut().insert("t/build".into(), 100);
    assert!(h.turn(NOW + 1).0.is_empty());
    let check = h.step("check");
    assert_eq!((check.at, check.wait.unwrap().on), (At::Held, On::Limit));
}
