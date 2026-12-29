//! Bots and tasks at one node, with places, a load and a clock of the test's own.

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Duration;

use super::*;
use crate::engine::{AskError, Host, Whole};
use crate::load::Load;
use crate::runs::Sign;
use serde_json::{json, Value};

const T0: u64 = 1_800_000_000_000;

#[derive(Default)]
struct Fake {
    now: AtomicU64,
    slots: usize,
    load: Mutex<Load>,
    /// The bots' sessions that go on, and what they may end with.
    at: Mutex<Vec<String>>,
    through: Mutex<Vec<String>>,
    /// Tasks' sessions, which count as workers like the bots'.
    workers: AtomicU64,
}

impl Host for Fake {
    fn now_ms(&self) -> u64 {
        self.now.load(Ordering::Relaxed)
    }
    fn secret(&self, _: &str) -> Result<String, String> {
        Err("none".into())
    }
    fn may_ask(&self) -> Result<(), AskError> {
        Ok(())
    }
    fn may_ask_beside(&self, starting: usize) -> Result<(), AskError> {
        let work = self.at.lock().unwrap().len() + self.workers.load(Ordering::Relaxed) as usize;
        if work + starting < self.slots {
            return Ok(());
        }
        Err(AskError::Later {
            reason: "every worker slot is taken".into(),
            until_ms: None,
        })
    }
    fn place(&self, starting: usize) -> Result<(), u32> {
        self.may_ask_beside(starting).map_err(|_| self.slots as u32)
    }
    fn load(&self) -> Load {
        *self.load.lock().unwrap()
    }
    fn ask(&self, _: &str, _: &str, _: Option<&str>, _: &AtomicBool) -> Result<String, AskError> {
        Err(AskError::Failed("nobody asks".into()))
    }
    fn work_in(&self, w: &Whole, stop: &AtomicBool) -> Result<String, AskError> {
        let key = w.run.task.clone().unwrap_or_default();
        self.at.lock().unwrap().push(key.clone());
        (w.on)(Sign::Started(7));
        (w.on)(Sign::Working);
        let through = || self.through.lock().unwrap().contains(&key);
        while !through() && !stop.load(Ordering::Relaxed) {
            std::thread::sleep(Duration::from_millis(1));
        }
        self.at.lock().unwrap().retain(|k| *k != key);
        Ok("[done]".into())
    }
    fn look_in(&self, _: &Whole, _: &AtomicBool) -> Result<String, AskError> {
        Ok("all there".into())
    }
    fn support(&self) -> Result<&'static str, String> {
        Ok("fake")
    }
}

struct Node {
    dir: PathBuf,
    host: Arc<Fake>,
    engine: Arc<Engine>,
}

impl Drop for Node {
    fn drop(&mut self) {
        self.engine.shutdown();
        for part in ["", "-ledger", "-backup", "-w1", "-w2"] {
            let _ = std::fs::remove_dir_all(format!("{}{part}", self.dir.display()));
        }
    }
}

fn node(slots: usize) -> Node {
    let dir = std::env::temp_dir().join(format!("deck-room-{}", crate::runs::random()));
    let host = Arc::new(Fake {
        now: T0.into(),
        slots,
        ..Default::default()
    });
    let engine = Engine::open(&dir, "me", host.clone()).unwrap();
    Node { dir, host, engine }
}

impl Node {
    fn folder(&self, name: &str) -> String {
        let dir = format!("{}-{name}", self.dir.display());
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }
    fn bot(&self, name: &str, folder: &str) -> String {
        let spec = json!({
            "contract": 2, "name": name, "queue": { "active": 3 }, "backfill": true, "life": { "kind": "persistent" },
            "work": { "agent": { "prompt": "Do it.", "workspace": folder } }, "limits": { "ai_per_day": 5000 },
        });
        let call = |method: &str, v: Value| {
            let r = self.engine.call(method, &v);
            r.unwrap_or_else(|e| panic!("{method}: {e:?}"))
        };
        let made = call(
            "create",
            json!({ "request_id": name, "spec": spec, "files": {} }),
        );
        let id = made["id"].as_str().unwrap().to_string();
        call("approve", json!({ "id": id, "version": 1 }));
        self.until("its trial", || {
            call("get", json!({ "id": id }))["trial"]["state"] == "ok"
        });
        call("start", json!({ "id": id }));
        id
    }
    fn event(&self, id: &str, key: &str) {
        let event = json!({ "id": id, "event": { "key": key } });
        self.engine.call("event", &event).unwrap();
    }
    fn until(&self, what: &str, f: impl Fn() -> bool) {
        for _ in 0..10_000 {
            if f() {
                return;
            }
            std::thread::sleep(Duration::from_millis(2));
        }
        panic!("never: {what}");
    }
    fn at(&self) -> Vec<String> {
        self.host.at.lock().unwrap().clone()
    }
    /// The bots' part looks once more, and whoever starts is there.
    fn tick(&self, ms: u64) {
        self.host.now.fetch_add(ms, Ordering::Relaxed);
        self.engine.tick(self.host.now_ms());
        self.until("every session is up", || {
            let bots = self.engine.lock();
            let mut runs = bots.values().flat_map(|l| l.runs.values());
            runs.all(|r| r.watch.pid.is_some())
        });
    }
    fn enter(&self, want: &Want) -> Result<(), Full> {
        self.engine.enter(want, self.host.now_ms())
    }
    fn ends(&self, key: &str) {
        self.host.through.lock().unwrap().push(key.into());
        self.until("it ends", || !self.at().contains(&key.to_string()));
    }
}

fn want(who: &str, weight: u64) -> Want {
    Want {
        who: who.into(),
        weight,
        ..Default::default()
    }
}

#[test]
fn bots_and_tasks_together_stay_within_the_places_of_the_node() {
    let n = node(2);
    let bot = n.bot("Atlas", &n.folder("w1"));
    assert_eq!(n.enter(&want("task/a", 5)), Ok(()));
    for key in ["T-1", "T-2"] {
        n.event(&bot, key);
    }
    n.tick(1000);
    // One is on its way, and one bot's fits beside it.
    assert_eq!(n.at(), ["T-1"]);
    assert_eq!(n.enter(&want("task/b", 5)), Err(Full::Workers { limit: 2 }));
    // Its session is up: it is counted once, not twice.
    n.host.workers.store(1, Ordering::Relaxed);
    n.engine.began(&want("task/a", 5));
    n.tick(1000);
    assert_eq!(n.at(), ["T-1"]);
    n.host.workers.store(0, Ordering::Relaxed);
    n.engine.leave("task/a");
    n.engine.leave("task/b");
    n.tick(1000);
    n.until("the second one", || n.at() == ["T-1", "T-2"]);
}

#[test]
fn the_next_place_is_for_whoever_waited_longer_or_matters_more() {
    let n = node(1);
    let bot = n.bot("Atlas", &n.folder("w1"));
    assert_eq!(n.enter(&want("task/a", 5)), Ok(()));
    n.event(&bot, "T-1");
    n.tick(1000);
    assert!(n.at().is_empty());
    // The bot's waits with 5: before a task of the same weight, after one of 6.
    n.engine.leave("task/a");
    let turn = Err(Full::Turn { who: bot.clone() });
    assert_eq!(n.enter(&want("task/b", 5)), turn);
    n.tick(1000);
    assert_eq!(n.at(), ["T-1"]);
    assert_eq!(
        n.enter(&want("task/heavy", 6)),
        Err(Full::Workers { limit: 1 })
    );
    n.event(&bot, "T-2");
    n.ends("T-1");
    n.tick(1000);
    assert!(n.at().is_empty(), "the task of 6 comes first");
    let turn = Err(Full::Turn {
        who: "task/heavy".into(),
    });
    assert_eq!(
        n.enter(&want("task/light", 1)),
        Err(Full::Turn { who: bot })
    );
    assert_eq!(n.enter(&want("task/heavy", 6)), Ok(()));
    n.engine.leave("task/heavy");
    // One that no longer asks holds up nobody.
    assert_ne!(n.enter(&want("task/light", 1)), turn);
    n.tick(ASKED_MS);
    assert_eq!(n.at(), ["T-2"]);
}

#[test]
fn a_folder_has_one_writer_be_it_a_bot_or_a_task() {
    let n = node(9);
    let (one, two) = (n.folder("w1"), n.folder("w2"));
    let bot = n.bot("Atlas", &one);
    let writes = |who: &str, folder: &str| Want {
        writes: Some(folder.into()),
        ..want(who, 5)
    };
    assert_eq!(n.enter(&writes("task/a", &format!("{one}/."))), Ok(()));
    let who = "task/a".to_string();
    assert_eq!(n.enter(&writes("task/b", &one)), Err(Full::Folder { who }));
    assert_eq!(n.enter(&writes("task/c", &two)), Ok(()));
    n.event(&bot, "T-1");
    n.tick(1000);
    assert!(n.at().is_empty());
    n.engine.leave("task/a");
    n.tick(1000);
    assert_eq!(n.at(), ["T-1"]);
    assert_eq!(
        n.enter(&writes("task/b", &one)),
        Err(Full::Folder { who: bot })
    );
}

#[test]
fn an_overloaded_node_starts_no_task_and_what_went_on_is_not_refused() {
    let n = node(1);
    *n.host.load.lock().unwrap() = Load {
        memory: Some(0.01),
        ..Default::default()
    };
    n.host.now.fetch_add(60_000, Ordering::Relaxed);
    assert!(matches!(
        n.enter(&want("task/a", 5)),
        Err(Full::Load { .. })
    ));
    *n.host.load.lock().unwrap() = Load::default();
    n.host.now.fetch_add(60_000, Ordering::Relaxed);
    n.engine.began(&want("task/a", 5));
    n.engine.began(&want("task/b", 5));
    // They are workers by themselves already, and have no second place here.
    n.host.workers.store(2, Ordering::Relaxed);
    assert_eq!(n.enter(&want("task/a", 5)), Ok(()));
    assert!(n.enter(&want("task/c", 5)).is_err());
}
