//! One made-up machine in a temporary folder: a server's data, two projects,
//! and sessions of the provider `demo`, whose program this test plays itself.
//! No window, no network, no program of a provider, no account.

use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use deck_agent::guard::{deeds, paths};
use deck_agent::proto;
use deck_agent::provider::session::Log;
use deck_agent::provider::{catalog, Adapter, Answer, Op, Outcome, Session, Start, Step, DEMO};
use deck_catalog::check::{Ran, Sandbox};
use deck_catalog::Disk;
use deck_constructs::ledger::{Ledger, Query, Record};
use deck_constructs::turn::FakeRoom;
use deck_work::brief::{self, Of};
use deck_work::desk::{By, Desk};
use deck_work::effects::{self, Named, Target};
use deck_work::files::FileTasks;
use deck_work::policy::{Call, CallPath, Decision, Loaded, Rulebook, Who};
use deck_work::review;
use deck_work::route::{route, Billing, Candidate, Choice, Limit};
use deck_work::task::{self, RoleRef, Task, Tasks};
use deck_work::tree::Left;
use deck_work::wait::{Node, Rests};
use serde_json::{json, Value};

pub const NOW: u64 = 1_800_000_000_000;
pub const MIN: u64 = 60_000;

pub struct World {
    pub dir: PathBuf,
    pub secrets: Vec<(String, String)>,
    pub tasks: FileTasks,
    pub ledger: Ledger,
    pub all: Disk,
    pub ways: Ways,
    pub gate: Rc<Gate>,
    pub now: Cell<u64>,
}

impl Drop for World {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

impl World {
    pub fn new(name: &str, secrets: Vec<(String, String)>) -> World {
        let name = format!("deck-orch-{name}-{}", deck_constructs::runs::random());
        let dir = std::env::temp_dir().join(name);
        std::fs::create_dir_all(dir.join("data")).unwrap();
        let data = dir.join("data");
        World {
            secrets,
            tasks: FileTasks::open(data.join("tasks")).unwrap(),
            ledger: Ledger::open(data.join("ledger")),
            all: Disk::new(data.join("catalog")),
            ways: Ways::default(),
            gate: Gate::of(None),
            now: Cell::new(NOW),
            dir,
        }
    }

    pub fn data(&self) -> PathBuf {
        self.dir.join("data")
    }

    /// The next server on the same files; nothing of the one before was told.
    pub fn restart(&mut self) {
        self.tasks = FileTasks::open(self.data().join("tasks")).unwrap();
        self.ledger = Ledger::open(self.data().join("ledger"));
    }

    pub fn later(&self, ms: u64) {
        self.now.set(self.now.get() + ms);
    }

    pub fn desk(&self) -> Desk<'_> {
        Desk {
            tasks: &self.tasks,
            ledger: Some(&self.ledger),
            secrets: self.secrets.clone(),
            now: self.now.get(),
        }
    }

    pub fn task(&self, id: &str) -> Task {
        self.tasks.get(id).unwrap()
    }

    /// The program of the task's attempt of now, by its mark.
    pub fn worker(&self, id: &str) -> By {
        let t = self.task(id);
        let a = t.attempt.as_ref().unwrap();
        By {
            pane: Some(a.pane.clone()),
            mark: Some(task::mark(&self.data(), &t.id, a.n, &a.token)),
        }
    }

    /// One look of the server: whoever's turn it is begins. `(task, provider)`
    pub fn turn(&self) -> Vec<(String, String)> {
        let mut rests = self.rests();
        let (d, room) = (self.desk(), FakeRoom::of(9));
        let begun = d.turn(&room, &self.ways, route, &mut rests, false);
        assert_eq!(begun.error, None);
        let up = |t: Task| {
            let a = t.attempt.unwrap();
            d.up(&t.id, a.n).unwrap();
            (t.id, a.provider)
        };
        begun.begun.into_iter().map(up).collect()
    }

    pub fn rests(&self) -> Rests {
        Rests::open(&self.data().join("rests.json"))
    }

    /// What the next session of the task is told.
    pub fn brief(&self, id: &str) -> String {
        let d = self.desk();
        let t = self.task(id);
        let children: Vec<Task> = t.children.iter().map(|c| self.task(c)).collect();
        let above: Vec<Task> = t.parent.iter().map(|p| self.task(p)).collect();
        let folder = |t: &Task| PathBuf::from(&t.cwd);
        let of = d.reviewed(&t).unwrap();
        let review = of.map(|of| review::told(&of, &review::tree(&folder(&of))));
        let of = Of {
            review,
            above: &above,
            children: &children,
            now: Some(brief::look(&folder(&t))),
            ..Default::default()
        };
        brief::brief(Some(&self.ledger), &t, of)
    }

    /// What the ledger has of a task, the oldest first.
    pub fn records(&self, task: &str) -> Vec<Record> {
        let of = Query {
            task: Some(task.into()),
            limit: 500,
            ..Default::default()
        };
        let mut found = self.ledger.search(&of).unwrap().0;
        found.sort_by_key(|r| r.seq);
        found
    }

    /// The transcript of a session, as the server reads it.
    pub fn transcript(&self, session: &str) -> String {
        let path = self
            .data()
            .join("sessions")
            .join(format!("{session}.jsonl"));
        std::fs::read_to_string(path).unwrap_or_default()
    }

    /// A project with one commit.
    pub fn project(&self, name: &str) -> String {
        let dir = self.dir.join(name);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("queue.txt"), "one\ntwo\n").unwrap();
        std::fs::write(dir.join(".gitignore"), ".env\n").unwrap();
        git(&dir, &["init", "-q"]);
        git(&dir, &["add", "."]);
        git(&dir, &["commit", "-qm", "first"]);
        dir.to_string_lossy().replace('\\', "/")
    }
}

pub fn git(dir: &Path, args: &[&str]) {
    let own = [
        "user.name=t",
        "user.email=t@example.com",
        "commit.gpgsign=false",
    ];
    let mut c = std::process::Command::new("git");
    c.arg("-C").arg(dir);
    for o in own {
        c.args(["-c", o]);
    }
    let out = c.args(args).output().unwrap();
    assert!(out.status.success(), "{args:?} {out:?}");
}

/// The policy, which every call of every session goes through, and how often
/// it would have asked the user.
pub struct Gate {
    book: Rulebook,
    pub calls: Cell<u32>,
    pub asks: Cell<u32>,
}

impl Gate {
    pub fn of(rules: Option<Value>) -> Rc<Gate> {
        let text = rules.map(|r| r.to_string());
        Rc::new(Gate {
            book: Rulebook::new(Loaded::of(Ok(text))),
            calls: Cell::new(0),
            asks: Cell::new(0),
        })
    }

    /// What the call would change outside, if it may be made. Read from it as
    /// the server's hook reads it.
    pub fn judge(&self, who: &Who, tool: &str, input: &Value) -> Vec<(effects::Kind, Target)> {
        let cwd = who.cwd.clone().unwrap_or_default();
        let effect = |d: deeds::Deed| {
            let kind = serde_json::from_value(json!(d.kind)).unwrap();
            let said = Named {
                kind,
                place: d.place,
                what: d.what,
                version: d.version,
                dir: d.dir.clone(),
            };
            (kind, effects::target(&said, &|_, _| None), d.dir)
        };
        let path = |n: paths::Named| CallPath {
            path: n.path,
            deep: n.deep,
        };
        let deeds = deeds::deeds(tool, input, &cwd).into_iter();
        let call = Call {
            tool: tool.into(),
            paths: paths::named(tool, input, &cwd)
                .into_iter()
                .map(path)
                .collect(),
            strange: paths::unread(tool, input),
            effects: deeds.map(effect).collect(),
            network: deeds::network(tool, input),
            model: deeds::starts_model(tool, input),
        };
        self.calls.set(self.calls.get() + 1);
        match self.book.judge(who, &call).decision {
            Decision::Ask { .. } => self.asks.set(self.asks.get() + 1),
            said => assert!(said.allowed(), "{tool} {input}: {said:?}"),
        }
        let all = call.effects.into_iter();
        all.map(|(kind, target, _)| (kind, target.expect("it is named")))
            .collect()
    }
}

/// Who calls: the task's attempt of now.
pub fn caller(t: &Task) -> Who {
    let a = t.attempt.clone().unwrap();
    Who {
        cwd: Some(t.cwd.clone()),
        provider: Some(a.provider),
        account: a.account,
        ..Default::default()
    }
}

/// The ways there are; `demo` stands for every provider here, and the names
/// only tell them apart.
pub struct Ways {
    pub all: RefCell<Vec<Candidate>>,
    pub roles: RefCell<BTreeMap<String, RoleRef>>,
}

impl Default for Ways {
    fn default() -> Ways {
        let way = |provider: &str| Candidate {
            choice: Choice {
                provider: provider.into(),
                account: Some(format!("{provider}:a")),
                model: None,
            },
            signed_in: true,
            billing: Billing::Confirmed,
            limit: Limit::HasRoom,
            can: [("bound".to_string(), true)].into(),
            context: None,
            images: false,
            policy: Decision::ALLOWED,
            running: 0,
            rest_until_ms: None,
        };
        Ways {
            all: RefCell::new(["one", "two"].map(way).into()),
            roles: Default::default(),
        }
    }
}

impl Node for Ways {
    fn ways(&self, _: &Task) -> Vec<Candidate> {
        self.all.borrow().clone()
    }
    fn role(&self, task: &Task) -> Result<Option<(RoleRef, Vec<String>)>, String> {
        let Some(id) = &task.role else {
            return Ok(None);
        };
        let role = self.roles.borrow().get(id).cloned();
        let role = role.ok_or(format!("there is no role {id}"))?;
        Ok(Some((role, Vec::new())))
    }
    fn order(&self) -> Vec<String> {
        vec!["one".into(), "two".into()]
    }
    fn left(&self, _: &Task) -> Left {
        Left::Gone
    }
    fn pane(&self, task: &Task) -> Result<String, String> {
        Ok(format!("pane of {}", task.id))
    }
}

/// A node without a sandbox: a script is never run.
pub struct NoSandbox;
impl Sandbox for NoSandbox {
    fn run(&self, _: &str, _: &str, _: u64) -> Ran {
        Ran::NoSandbox {
            why: "none here".into(),
        }
    }
}

/// A session of `demo`: the translator and the log of the host are real, the
/// lines of its program are written here.
pub struct Chat {
    demo: Box<dyn Adapter>,
    log: Log,
    gate: Rc<Gate>,
    who: Who,
    pub id: String,
    n: u32,
}

impl Chat {
    /// Of the task's attempt of now, which is told its brief.
    pub fn of(world: &World, task: &str) -> Chat {
        let t = world.task(task);
        let who = caller(&t);
        let id = t.attempt.unwrap().session;
        let mut demo = catalog::adapter(DEMO).unwrap();
        let session = Session::New { id: id.clone() };
        let start = Start {
            session,
            cwd: t.cwd.clone().into(),
            model: None,
            mode: None,
            home: None,
            program: None,
            prompt: None,
            settings: None,
            bound: true,
            kit: None,
            args: vec![],
        };
        demo.launch(&start).unwrap();
        let mut log = Log::new(&world.data().join("sessions"), "e1");
        log.open(DEMO, &id, Path::new(&t.cwd), None);
        let mut chat = Chat {
            demo,
            log,
            gate: world.gate.clone(),
            who,
            id: id.clone(),
            n: 0,
        };
        chat.hears(json!({ "hello": id }));
        chat.told(&world.brief(task));
        chat
    }

    pub fn told(&mut self, text: &str) {
        self.n += 1;
        let id = format!("{}-m{}", self.id, self.n);
        let row = proto::user_message(text, &[], Some(&id)).unwrap();
        let say = Op::Say {
            id: id.clone(),
            row,
        };
        assert_eq!(self.demo.op(&say).unwrap().write.len(), 1);
        self.hears(json!({ "taken": id }));
    }

    fn keep(&mut self, step: &Step) -> Vec<Value> {
        let rows = step.rows.iter().map(|r| serde_json::from_str(r).unwrap());
        rows.map(|r| self.log.row(r, NOW).unwrap()).collect()
    }

    /// A line of the program.
    fn hears(&mut self, line: Value) -> (Step, Vec<Value>) {
        let step = self.demo.line(&line.to_string());
        let rows = self.keep(&step);
        (step, rows)
    }

    /// A command it asks for, which the policy judges and which answers `said`.
    pub fn did(&mut self, command: &str, said: &str, ok: bool) -> String {
        self.used("Bash", json!({ "command": command }), said, ok)
    }

    pub fn used(&mut self, tool: &str, input: Value, said: &str, ok: bool) -> String {
        self.n += 1;
        let id = format!("{}-c{}", self.id, self.n);
        let line = json!({ "call": id, "tool": tool, "input": input });
        let (step, _) = self.hears(line);
        assert_eq!(step.calls[0].tool, tool);
        self.gate.judge(&self.who, tool, &input);
        let (call, answer) = (id.clone(), Answer::Allow { input: None });
        self.demo.op(&Op::Answer { call, answer }).unwrap();
        // The demo has no rows for a call: they are as a transcript has them.
        let asks = json!({ "type": "tool_use", "id": id, "name": tool, "input": input });
        let answers =
            json!({ "type": "tool_result", "tool_use_id": id, "is_error": !ok, "content": said });
        for (role, block) in [("assistant", asks), ("user", answers)] {
            let row = json!({ "type": role, "message": { "role": role, "content": [block] } });
            self.log.row(row, NOW).unwrap();
        }
        id
    }

    pub fn says(&mut self, text: &str) {
        self.hears(json!({ "text": text }));
    }

    /// The turn ends so, with one result.
    pub fn ends(&mut self, outcome: Outcome) {
        let (_, rows) = self.hears(json!({ "end": outcome }));
        assert_eq!((rows.len(), Outcome::of(&rows[0])), (1, Some(outcome)));
    }

    /// Its program is gone in the middle of a turn.
    pub fn dies(mut self) -> Outcome {
        let step = self.demo.ended(None);
        let rows = self.keep(&step);
        assert_eq!(rows.len(), 1);
        Outcome::of(&rows[0]).unwrap()
    }
}
