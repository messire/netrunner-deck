use std::cell::RefCell;

use super::*;
use crate::fake::MemoryTasks;
use crate::files::FileTasks;
use crate::policy::Decision;
use crate::route::{route, Billing, Limit};
use crate::task::{Open, Tasks};
use deck_constructs::turn::FakeRoom;

const NOW: u64 = 1_800_000_000_000;
const MIN: u64 = 60_000;

struct Dir(PathBuf);
impl Drop for Dir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}
fn dir() -> Dir {
    let d = std::env::temp_dir().join(format!("deck-wait-{}", deck_constructs::runs::random()));
    std::fs::create_dir_all(&d).unwrap();
    Dir(d)
}

fn way(provider: &str, limit: Limit) -> Candidate {
    Candidate {
        choice: Choice {
            provider: provider.into(),
            ..Default::default()
        },
        signed_in: true,
        billing: Billing::Confirmed,
        limit,
        can: [("bound".to_string(), true)].into(),
        context: None,
        images: false,
        policy: Decision::ALLOWED,
        running: 0,
        rest_until_ms: None,
    }
}

/// This many ways, each as the test says it is.
struct Ways(RefCell<Vec<Candidate>>, RefCell<Left>);
impl Ways {
    fn of(all: &[(&str, Limit)]) -> Ways {
        let all = all.iter().map(|(p, l)| way(p, l.clone()));
        Ways(RefCell::new(all.collect()), RefCell::new(Left::Gone))
    }
    fn set(&self, provider: &str, f: impl Fn(&mut Candidate)) {
        let mut all = self.0.borrow_mut();
        all.iter_mut()
            .filter(|c| c.choice.provider == provider)
            .for_each(f);
    }
}
impl Node for Ways {
    fn ways(&self, _: &Task) -> Vec<Candidate> {
        self.0.borrow().clone()
    }
    fn role(&self, task: &Task) -> Result<Option<(RoleRef, Vec<String>)>, String> {
        let Some(id) = &task.role else {
            return Ok(None);
        };
        if id != "tester" {
            return Err(format!("there is no role {id}"));
        }
        let role = RoleRef {
            id: id.clone(),
            version: 2,
            hash: "h".into(),
        };
        Ok(Some((role, vec!["demo".into()])))
    }
    fn order(&self) -> Vec<String> {
        vec!["claude".into(), "codex".into(), "demo".into()]
    }
    fn left(&self, _: &Task) -> Left {
        self.1.borrow().clone()
    }
    fn pane(&self, task: &Task) -> Result<String, String> {
        let had = task.attempt.as_ref().map(|a| a.pane.clone());
        Ok(had.unwrap_or_else(|| format!("pane of {}", task.id)))
    }
}

fn desk(tasks: &dyn Tasks, now: u64) -> Desk<'_> {
    Desk {
        tasks,
        ledger: None,
        secrets: Vec::new(),
        now,
    }
}

fn open(tasks: &dyn Tasks, id: &str, cwd: &str) -> Task {
    let o = Open {
        id: Some(id.into()),
        goal: format!("goal of {id}"),
        cwd: Some(cwd.into()),
        ..Default::default()
    };
    let d = desk(tasks, NOW);
    d.open(&o, &Default::default(), None, None, None).unwrap()
}

/// One look, and every program that is to start does. Which tasks began, and where.
fn turn(
    tasks: &dyn Tasks,
    room: &FakeRoom,
    ways: &Ways,
    rests: &mut Rests,
    now: u64,
    news: bool,
) -> Vec<(String, String)> {
    let d = desk(tasks, now);
    if news {
        rests.news().unwrap();
    }
    let t = d.turn(room, ways, route, rests, news);
    assert_eq!(t.error, None);
    let begun = t.begun;
    let up = |t: Task| {
        let a = t.attempt.unwrap();
        assert_eq!(t.at, At::Starting);
        d.up(&t.id, a.n).unwrap();
        (t.id, a.provider)
    };
    begun.into_iter().map(up).collect()
}
fn went(id: &str, provider: &str) -> Vec<(String, String)> {
    vec![(id.into(), provider.into())]
}

#[test]
fn a_task_goes_from_claude_to_another_one_and_back() {
    let (tasks, dir, room) = (MemoryTasks::default(), dir(), FakeRoom::of(9));
    let mut rests = Rests::open(&dir.0.join("rests.json"));
    let ways = Ways::of(&[("claude", Limit::HasRoom), ("codex", Limit::HasRoom)]);
    open(&tasks, "t", "/w");
    assert_eq!(
        turn(&tasks, &room, &ways, &mut rests, NOW, false),
        went("t", "claude")
    );
    let until = NOW + 30 * MIN;
    let d = desk(&tasks, NOW);
    d.stopped(&mut rests, "t", 1, "limit", Some(until)).unwrap();
    // Said twice, or by who is late: once.
    let once = tasks.get("t").unwrap();
    d.stopped(&mut rests, "t", 1, "limit", None).unwrap();
    assert_eq!(tasks.get("t").unwrap(), once);
    let next = turn(&tasks, &room, &ways, &mut rests, NOW + 1, false);
    assert_eq!(next, went("t", "codex"));
    // A slow line and a full server change no hands.
    for fault in ["network", "overloaded"] {
        let before = tasks.get("t").unwrap();
        assert_eq!(
            d.stopped(&mut rests, "t", 2, fault, None).unwrap(),
            before,
            "{fault}"
        );
    }
    let later = until + MIN;
    let d = desk(&tasks, later);
    d.stopped(&mut rests, "t", 2, "auth", None).unwrap();
    let back = turn(&tasks, &room, &ways, &mut rests, later, false);
    assert_eq!(back, went("t", "claude"));
    let t = tasks.get("t").unwrap();
    let a = t.attempt.unwrap();
    assert_eq!(
        (a.n, a.pane.as_str(), t.switches.len()),
        (3, "pane of t", 2)
    );
}

#[test]
fn used_up_restart_and_reset_make_one_attempt() {
    let (dir, room) = (dir(), FakeRoom::of(9));
    let (kept, resting) = (dir.0.join("tasks"), dir.0.join("rests.json"));
    let ways = Ways::of(&[("claude", Limit::HasRoom)]);
    let until = NOW + 90 * MIN;
    {
        let tasks = FileTasks::open(kept.clone()).unwrap();
        let mut rests = Rests::open(&resting);
        open(&tasks, "t", "/w");
        turn(&tasks, &room, &ways, &mut rests, NOW, false);
        let d = desk(&tasks, NOW);
        d.stopped(&mut rests, "t", 1, "limit", Some(until)).unwrap();
        assert!(turn(&tasks, &room, &ways, &mut rests, NOW, false).is_empty());
    }
    // The server is another one, and its clock went back in between.
    let (tasks, room) = (FileTasks::open(kept.clone()).unwrap(), FakeRoom::of(9));
    let mut rests = Rests::open(&resting);
    let d = desk(&tasks, NOW);
    d.loaded(|_| Some(false)).unwrap();
    let t = tasks.get("t").unwrap();
    let wait = t.wait.clone().unwrap();
    assert_eq!(
        (t.at, wait.on, wait.until_ms),
        (At::Waiting, On::Account, Some(until))
    );
    let mut began = 0;
    for now in [
        NOW - 120 * MIN,
        NOW,
        until - 1,
        until,
        until + 1,
        until + MIN,
    ] {
        began += turn(&tasks, &room, &ways, &mut rests, now, false).len();
        assert_eq!(began, usize::from(now >= until), "{now}");
        assert_eq!(tasks.get("t").unwrap().attempt.unwrap().n, 1 + began as u32);
    }
    // The reset is told of twice.
    assert!(turn(&tasks, &room, &ways, &mut rests, until + MIN, true).is_empty());
    // One that was about to start when the server went starts once more, not twice.
    d.stopped(&mut rests, "t", 2, "lost", None).unwrap();
    let d = desk(&tasks, until + 20 * MIN);
    assert_eq!(
        d.turn(&room, &ways, route, &mut rests, false).begun.len(),
        1
    );
    drop(tasks);
    let tasks = FileTasks::open(kept).unwrap();
    let d = desk(&tasks, until + 21 * MIN);
    d.loaded(|_| Some(false)).unwrap();
    let again = turn(
        &tasks,
        &FakeRoom::of(9),
        &ways,
        &mut rests,
        until + 21 * MIN,
        false,
    );
    assert_eq!(again, went("t", "claude"));
}

#[test]
fn three_limits_wait_for_the_first_that_ends_and_unknown_ones_ever_longer() {
    let (tasks, dir, room) = (MemoryTasks::default(), dir(), FakeRoom::of(9));
    let path = dir.0.join("rests.json");
    let mut rests = Rests::open(&path);
    let used = |min: u64| Limit::UsedUp {
        until_ms: Some(NOW + min * MIN),
    };
    let ways = Ways::of(&[
        ("claude", used(90)),
        ("codex", used(40)),
        ("demo", used(70)),
    ]);
    open(&tasks, "t", "/w");
    assert!(turn(&tasks, &room, &ways, &mut rests, NOW, false).is_empty());
    let wait = tasks.get("t").unwrap().wait.unwrap();
    assert_eq!(wait.until_ms, Some(NOW + 40 * MIN));
    let begun = turn(&tasks, &room, &ways, &mut rests, NOW + 40 * MIN, false);
    assert_eq!(begun, went("t", "codex"));

    // Nobody says until when: each time longer, also with a new server.
    ways.0.borrow_mut().retain(|c| c.choice.provider == "codex");
    let (mut now, mut n, mut pauses) = (NOW + 41 * MIN, 1, Vec::new());
    for _ in 0..4 {
        let d = desk(&tasks, now);
        d.stopped(&mut rests, "t", n, "limit", None).unwrap();
        rests = Rests::open(&path);
        assert!(turn(&tasks, &room, &ways, &mut rests, now, false).is_empty());
        let until = tasks.get("t").unwrap().wait.unwrap().until_ms.unwrap();
        pauses.push((until - now) / MIN);
        now = until;
        n += 1;
        assert_eq!(
            turn(&tasks, &room, &ways, &mut rests, now, false),
            went("t", "codex")
        );
    }
    assert_eq!(pauses, [10, 20, 40, 60]);
    let to = tasks.get("t").unwrap().attempt.unwrap();
    rests.works(&choice(&to)).unwrap();
    desk(&tasks, now)
        .stopped(&mut rests, "t", n, "limit", None)
        .unwrap();
    assert_eq!(rests.until(&choice(&to), now), Some(now + 10 * MIN));
}

#[test]
fn it_changes_hands_three_times_an_hour_and_a_new_server_counts_on() {
    let (dir, room) = (dir(), FakeRoom::of(9));
    let kept = dir.0.join("tasks");
    let ways = Ways::of(&[("claude", Limit::HasRoom), ("codex", Limit::HasRoom)]);
    let mut now = NOW;
    open(&FileTasks::open(kept.clone()).unwrap(), "t", "/w");
    let mut last = String::new();
    for n in 1..=4 {
        let tasks = FileTasks::open(kept.clone()).unwrap();
        // Rests of its own each time: only the changes are counted here.
        let mut rests = Rests::open(&dir.0.join(format!("rests{n}.json")));
        let begun = turn(&tasks, &room, &ways, &mut rests, now, false);
        assert_eq!(begun.len(), 1);
        assert_ne!(begun[0].1, last);
        last = begun[0].1.clone();
        let d = desk(&tasks, now);
        let until = now + 20 * MIN;
        // Only where it was is used up at the next look.
        for p in ["claude", "codex"] {
            let used = n < 4 && p == last;
            ways.set(p, |c| {
                c.limit = if used {
                    Limit::UsedUp {
                        until_ms: Some(until),
                    }
                } else {
                    Limit::HasRoom
                }
            });
        }
        d.stopped(&mut rests, "t", n, "limit", Some(until)).unwrap();
        now += MIN;
        if n < 4 {
            continue;
        }
        assert_eq!(tasks.get("t").unwrap().switches.len(), 3);
        // The other one has room, and it waits for its own.
        assert!(turn(&tasks, &room, &ways, &mut rests, now, false).is_empty());
        let t = tasks.get("t").unwrap();
        assert_eq!((t.at, t.wait.unwrap().until_ms), (At::Waiting, Some(until)));
        let begun = turn(&tasks, &room, &ways, &mut rests, until, false);
        assert_eq!(begun, went("t", &last));
    }
}

#[test]
fn two_hundred_wait_and_as_many_start_as_there_are_places() {
    let (tasks, dir, room) = (MemoryTasks::default(), dir(), FakeRoom::of(3));
    let mut rests = Rests::open(&dir.0.join("rests.json"));
    let until = NOW + MIN;
    let ways = Ways::of(&[(
        "claude",
        Limit::UsedUp {
            until_ms: Some(until),
        },
    )]);
    for n in 0..200 {
        open(&tasks, &format!("t{n:03}"), &format!("/w{n}"));
    }
    let mut first = tasks.get("t150").unwrap();
    first.priority = Some(9);
    tasks.put(&first).unwrap();
    assert!(turn(&tasks, &room, &ways, &mut rests, NOW, false).is_empty());
    let revs = |tasks: &MemoryTasks| -> u64 { tasks.all().unwrap().iter().map(|t| t.rev).sum() };
    let before = revs(&tasks);
    turn(&tasks, &room, &ways, &mut rests, NOW + 1, false);
    assert_eq!(revs(&tasks), before, "waiting writes nothing");

    ways.set("claude", |c| c.limit = Limit::HasRoom);
    let begun = turn(&tasks, &room, &ways, &mut rests, NOW + 2, true);
    let ids: Vec<&str> = begun.iter().map(|(id, _)| &**id).collect();
    assert_eq!(ids, ["t150", "t000", "t001"]);
    assert!(turn(&tasks, &room, &ways, &mut rests, NOW + 3, true).is_empty());
    let t = tasks.get("t002").unwrap();
    assert_eq!((t.at, t.wait.unwrap().on), (At::Queued, On::Room));
    // One ends: its place goes to the next.
    let user = Default::default();
    desk(&tasks, NOW + 4)
        .done("t000", None, "there", &user)
        .unwrap();
    // How much room there is is known again only after a look: still one more.
    let begun = turn(&tasks, &room, &ways, &mut rests, NOW + 5, false);
    assert_eq!(begun, went("t002", "claude"));
    assert_eq!(at_work(&tasks.all().unwrap()).len(), 3);
}

#[test]
fn where_the_room_is_not_known_one_works_at_a_time_and_a_folder_has_one_writer() {
    let (tasks, dir, room) = (MemoryTasks::default(), dir(), FakeRoom::of(9));
    let mut rests = Rests::open(&dir.0.join("rests.json"));
    let ways = Ways::of(&[("claude", Limit::HasRoom)]);
    open(&tasks, "a", "/w");
    open(&tasks, "b", "/w");
    let begun = turn(&tasks, &room, &ways, &mut rests, NOW, false);
    assert_eq!(begun, went("a", "claude"));
    let wait = tasks.get("b").unwrap().wait.unwrap();
    assert_eq!((wait.on, wait.what.contains("task/a")), (On::Room, true));
    ways.set("claude", |c| c.limit = Limit::NotKnown);
    open(&tasks, "c", "/other");
    assert!(turn(&tasks, &room, &ways, &mut rests, NOW, false).is_empty());
    let wait = tasks.get("c").unwrap().wait.unwrap();
    assert_eq!(wait.on, On::Account);
    let user = Default::default();
    desk(&tasks, NOW).cancel("a", None, &user).unwrap();
    let begun = turn(&tasks, &room, &ways, &mut rests, NOW + 60 * MIN, false);
    assert_eq!(begun.len(), 1);
}

#[test]
fn the_policy_is_asked_when_it_starts_and_a_no_waits_for_news() {
    let (tasks, dir, room) = (MemoryTasks::default(), dir(), FakeRoom::of(9));
    let mut rests = Rests::open(&dir.0.join("rests.json"));
    let until = Some(NOW + MIN);
    let ways = Ways::of(&[("claude", Limit::UsedUp { until_ms: until })]);
    open(&tasks, "t", "/w");
    turn(&tasks, &room, &ways, &mut rests, NOW, false);
    ways.set("claude", |c| {
        c.limit = Limit::HasRoom;
        c.policy = Decision::Denied {
            why: "this account is not named".into(),
            instead: None,
        }
    });
    let later = NOW + MIN;
    assert!(turn(&tasks, &room, &ways, &mut rests, later, false).is_empty());
    let t = tasks.get("t").unwrap();
    assert_eq!(t.at, At::Held);
    assert!(t.wait.unwrap().what.contains("not named"));
    ways.set("claude", |c| c.policy = Decision::ALLOWED);
    assert!(turn(&tasks, &room, &ways, &mut rests, later + 60 * MIN, false).is_empty());
    let begun = turn(&tasks, &room, &ways, &mut rests, later, true);
    assert_eq!(begun, went("t", "claude"));
}

#[test]
fn it_is_handed_over_by_name_and_the_name_stays() {
    let (tasks, dir, room) = (MemoryTasks::default(), dir(), FakeRoom::of(9));
    let mut rests = Rests::open(&dir.0.join("rests.json"));
    let ways = Ways::of(&[("claude", Limit::HasRoom), ("demo", Limit::HasRoom)]);
    open(&tasks, "t", "/w");
    turn(&tasks, &room, &ways, &mut rests, NOW, false);
    let d = desk(&tasks, NOW);
    let mut h = crate::task::Handover {
        id: "t".into(),
        rev: 1,
        to: Some(way("demo", Limit::HasRoom).choice),
        why: "the user asked".into(),
    };
    let user = Default::default();
    assert_eq!(d.handover(&h, &user).unwrap_err().0, "conflict");
    h.rev = tasks.get("t").unwrap().rev;
    d.handover(&h, &user).unwrap();
    let begun = turn(&tasks, &room, &ways, &mut rests, NOW, false);
    assert_eq!(begun, went("t", "demo"));
    d.stopped(&mut rests, "t", 2, "limit", Some(NOW + MIN))
        .unwrap();
    assert!(turn(&tasks, &room, &ways, &mut rests, NOW, false).is_empty());
    let begun = turn(&tasks, &room, &ways, &mut rests, NOW + MIN, false);
    assert_eq!(begun, went("t", "demo"));
}

#[test]
fn nobody_goes_on_beside_what_the_one_before_left_running() {
    let (tasks, dir, room) = (MemoryTasks::default(), dir(), FakeRoom::of(9));
    let mut rests = Rests::open(&dir.0.join("rests.json"));
    let ways = Ways::of(&[("claude", Limit::HasRoom)]);
    open(&tasks, "t", "/w");
    turn(&tasks, &room, &ways, &mut rests, NOW, false);
    let d = desk(&tasks, NOW);
    d.cut("t", 1, "the program went", None).unwrap();
    *ways.1.borrow_mut() = Left::Runs(1);
    assert!(turn(&tasks, &room, &ways, &mut rests, NOW, false).is_empty());
    let t = tasks.get("t").unwrap();
    assert_eq!((t.at, t.wait.unwrap().on), (At::Held, On::Tree));
    *ways.1.borrow_mut() = Left::Gone;
    let begun = turn(&tasks, &room, &ways, &mut rests, NOW + MIN, false);
    assert_eq!(begun, went("t", "claude"));
}

#[test]
fn a_role_says_what_it_prefers_and_one_that_is_not_there_holds_the_task() {
    let (tasks, dir, room) = (MemoryTasks::default(), dir(), FakeRoom::of(9));
    let mut rests = Rests::open(&dir.0.join("rests.json"));
    let ways = Ways::of(&[("claude", Limit::HasRoom), ("demo", Limit::HasRoom)]);
    for (id, role) in [("a", "tester"), ("b", "nobody")] {
        let mut t = open(&tasks, id, &format!("/{id}"));
        t.role = Some(role.into());
        tasks.put(&t).unwrap();
    }
    let begun = turn(&tasks, &room, &ways, &mut rests, NOW, false);
    assert_eq!(begun, went("a", "demo"));
    let role = tasks.get("a").unwrap().attempt.unwrap().role.unwrap();
    assert_eq!((role.id.as_str(), role.version), ("tester", 2));
    assert_eq!(tasks.get("b").unwrap().at, At::Held);
}

#[test]
fn every_attempt_that_ended_is_seen_once() {
    let task = |n: u32, live: bool, at: At| Task {
        id: "t".into(),
        at,
        moved_ms: NOW,
        attempt: Some(crate::task::Attempt {
            n,
            ended_ms: (!live).then_some(NOW),
            ..Default::default()
        }),
        ..Default::default()
    };
    let end = |n, cut| End {
        task: "t".into(),
        n,
        cut,
        stop: false,
    };
    let mut ends = Ends::default();
    let mut look = |t: Task| ends.look(&[t], NOW);
    assert_eq!(look(task(1, true, At::Running)), (vec![], vec![]));
    // It ended and the next one began between two looks.
    assert_eq!(
        look(task(2, true, At::Starting)),
        (vec![end(1, true)], vec![])
    );
    assert_eq!(look(task(2, true, At::Running)), (vec![], vec![]));
    let done = (vec![end(2, false)], vec!["t".to_string()]);
    assert_eq!(look(task(2, false, At::Done)), done);
    assert_eq!(look(task(2, false, At::Done)), (vec![], vec![]));
    // The next server: the last one once more, and not what is long over.
    let mut next = Ends::default();
    assert_eq!(next.look(&[task(2, false, At::Done)], NOW), done);
    let old = Ends::default().look(&[task(2, false, At::Done)], NOW + 2 * LONG_OVER_MS);
    assert_eq!(old, (vec![], vec![]));
}

/// The disk is full for this one.
struct FullFor<'a>(&'a MemoryTasks, &'a str);
impl Tasks for FullFor<'_> {
    fn all(&self) -> Result<Vec<Task>, crate::task::StoreError> {
        self.0.all()
    }
    fn get(&self, id: &str) -> Result<Task, crate::task::StoreError> {
        self.0.get(id)
    }
    fn put(&self, task: &Task) -> Result<Task, crate::task::StoreError> {
        if task.id == self.1 {
            return Err(crate::task::StoreError::Disk("no space left".into()));
        }
        self.0.put(task)
    }
}

#[test]
fn another_look_ends_no_rest() {
    let (tasks, dir, room) = (MemoryTasks::default(), dir(), FakeRoom::of(9));
    let mut rests = Rests::open(&dir.0.join("rests.json"));
    let ways = Ways::of(&[("claude", Limit::HasRoom)]);
    let mut lost = open(&tasks, "a", "/a");
    lost.role = Some("nobody".into());
    tasks.put(&lost).unwrap();
    open(&tasks, "t", "/w");
    turn(&tasks, &room, &ways, &mut rests, NOW, false);
    let d = desk(&tasks, NOW);
    d.stopped(&mut rests, "t", 1, "auth", None).unwrap();
    assert_eq!(tasks.get("a").unwrap().at, At::Held);
    let mut lost = tasks.get("a").unwrap();
    lost.role = None;
    tasks.put(&lost).unwrap();
    // A role is there now: `a` is looked at, and the account that refused rests.
    let t = d.turn(&room, &ways, route, &mut rests, true);
    assert_eq!((t.error, t.begun.len()), (None, 0));
    assert_eq!(tasks.get("a").unwrap().at, At::Waiting);
    // Another login ends the rest.
    let begun = turn(&tasks, &room, &ways, &mut rests, NOW, true);
    assert_eq!(begun.len(), 2);
}

#[test]
fn what_began_before_the_disk_was_full_begins() {
    let (tasks, dir, room) = (MemoryTasks::default(), dir(), FakeRoom::of(9));
    let mut rests = Rests::open(&dir.0.join("rests.json"));
    let ways = Ways::of(&[("claude", Limit::HasRoom)]);
    open(&tasks, "a", "/a");
    open(&tasks, "b", "/b");
    let full = FullFor(&tasks, "b");
    let turn = desk(&full, NOW).turn(&room, &ways, route, &mut rests, false);
    assert_eq!(turn.error.unwrap().0, "disk");
    let begun: Vec<&str> = turn.begun.iter().map(|t| &*t.id).collect();
    assert_eq!(begun, ["a"]);
}

#[test]
fn a_folder_is_not_given_away_while_something_of_the_one_before_runs() {
    let (tasks, dir, room) = (MemoryTasks::default(), dir(), FakeRoom::of(9));
    let mut rests = Rests::open(&dir.0.join("rests.json"));
    let ways = Ways::of(&[("claude", Limit::HasRoom)]);
    open(&tasks, "t", "/w");
    turn(&tasks, &room, &ways, &mut rests, NOW, false);
    open(&tasks, "next", "/w");
    let d = desk(&tasks, NOW);
    d.cut("t", 1, "the program went", None).unwrap();
    *ways.1.borrow_mut() = Left::Runs(1);
    // Also for a server that has just started, whose room knows nobody.
    for (room, at) in [(&room, NOW), (&room, NOW + 1), (&FakeRoom::of(9), NOW + 2)] {
        assert!(turn(&tasks, room, &ways, &mut rests, at, false).is_empty());
        let wait = tasks.get("next").unwrap().wait.unwrap();
        assert_eq!((wait.on, wait.what.contains("task/t")), (On::Room, true));
    }
    *ways.1.borrow_mut() = Left::Gone;
    let begun = turn(&tasks, &room, &ways, &mut rests, NOW + MIN, false);
    assert_eq!(begun, went("t", "claude"));
}

#[test]
fn a_step_does_not_wait_for_the_one_that_waits_for_it() {
    let (tasks, dir, room) = (MemoryTasks::default(), dir(), FakeRoom::of(9));
    let mut rests = Rests::open(&dir.0.join("rests.json"));
    // Of what is not known one works at a time.
    let ways = Ways::of(&[("claude", Limit::NotKnown)]);
    open(&tasks, "m", "/m");
    let begun = turn(&tasks, &room, &ways, &mut rests, NOW, false);
    assert_eq!(begun, went("m", "claude"));
    let mut step = open(&tasks, "s", "/s");
    (step.id, step.rev, step.parent) = ("m/s".into(), 0, Some("m".into()));
    tasks.put(&step).unwrap();
    let begun = turn(&tasks, &room, &ways, &mut rests, NOW + 60 * MIN, false);
    // `s` beside it is no step of `m`.
    assert_eq!(begun, went("m/s", "claude"));
}

#[test]
fn what_is_left_of_an_attempt_that_was_cut_is_ended_also_after_a_restart() {
    let task = |at: At, on: Option<On>, unmarked| Task {
        id: "t".into(),
        at,
        moved_ms: NOW,
        wait: on.map(|on| Wait {
            on,
            what: String::new(),
            until_ms: None,
            looks: 0,
        }),
        attempt: Some(crate::task::Attempt {
            n: 1,
            ended_ms: Some(NOW),
            unmarked,
            ..Default::default()
        }),
        ..Default::default()
    };
    // What a server that was killed right after its write left on disk.
    let stops = |t: Task| Ends::default().look(&[t], NOW).0[0].stop;
    assert!(stops(task(At::Interrupted, None, false)));
    assert!(stops(task(At::Held, Some(On::Limit), false)));
    assert!(stops(task(At::Failed, Some(On::User), false)));
    assert!(stops(task(At::Cancelled, None, false)));
    // The user's own chat, and who has said its word and ends by itself.
    assert!(!stops(task(At::Cancelled, None, true)));
    assert!(!stops(task(At::Done, None, false)));
    assert!(!stops(task(At::Waiting, Some(On::Review), false)));
}

#[test]
fn only_what_computes_moves() {
    let mut still = Still::default();
    let mut busy = 500;
    let mut at = |ms: u64, more: u64| {
        busy += more;
        still.since("t/a1", busy, NOW + ms) - NOW
    };
    assert_eq!(at(0, 0), 0);
    // It wakes up now and then: 20 ms in 5 s.
    assert_eq!(at(5_000, 20), 0);
    assert_eq!(at(10_000, 20), 0);
    // Too soon to say; it is not lost.
    assert_eq!(at(10_500, 300), 0);
    assert_eq!(at(15_000, 0), 15_000);
    assert_eq!(at(20_000, 0), 15_000);
    assert_eq!(still.since("t/a2", 0, NOW + 20_000), NOW + 20_000);
}

#[test]
fn calls_count_until_their_turn_is_told() {
    let mut calls = Calls::new();
    let call = |id: &str| serde_json::json!({ "type": "assistant", "message": { "id": id } });
    // One call comes in several rows.
    for id in ["m1", "m1", "sub", "m1"] {
        calls.heard("s", &call(id));
    }
    calls.heard("other", &call("m1"));
    assert_eq!(calls.of(["s", "before"].into_iter()), 2);
    calls.heard("s", &serde_json::json!({ "type": "result" }));
    assert_eq!(calls.of(["s"].into_iter()), 0);

    let spent = |tokens, calls| Spent { tokens, calls }.tokens();
    assert_eq!(spent(None, 2), 2 * crate::steps::CALL_TOKENS);
    assert_eq!(spent(Some(70_000), 1), 70_000 + crate::steps::CALL_TOKENS);
    assert_eq!(spent(Some(70_000), 0), 70_000);
}
