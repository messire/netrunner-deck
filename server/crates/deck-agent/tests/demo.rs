//! A provider that is not Claude, from its program to what Deck reads: the
//! demo, with the program in `examples/fake_agent.rs`.

use std::io::{BufRead, BufReader, Lines, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};

use deck_agent::echoes::{Next, Sends};
use deck_agent::provider::session::{head, Log};
use deck_agent::provider::{asks, catalog, claude, Adapter, Answer, Op, Outcome, Session, Start};
use deck_agent::provider::{Step, DEMO, REFUSED_TOOLS};
use deck_agent::{proto, Status, Tracker};
use serde_json::Value;

fn program() -> PathBuf {
    let me = std::env::current_exe().unwrap();
    let built = me.parent().and_then(Path::parent).unwrap();
    built
        .join("examples")
        .join(format!("fake_agent{}", std::env::consts::EXE_SUFFIX))
}

/// As the host does it, without the server.
struct Chat {
    adapter: Box<dyn Adapter>,
    child: Child,
    stdin: ChildStdin,
    stdout: Lines<BufReader<ChildStdout>>,
    log: Log,
    sends: Sends,
    tracker: Tracker,
}

impl Chat {
    fn open(dir: &Path, epoch: &str, session: Session, model: &str) -> Chat {
        let (Session::New { id } | Session::Resume { id, .. } | Session::ResumeAt { id, .. }) =
            &session;
        let id = id.clone();
        let mut adapter = catalog::adapter(DEMO).unwrap();
        let launch = adapter
            .launch(&Start {
                session,
                cwd: dir.into(),
                model: Some(model.into()),
                mode: None,
                home: None,
                program: Some(program()),
                prompt: Some("MAIN".into()),
                settings: None,
                bound: false,
                kit: None,
                args: vec![],
            })
            .unwrap();
        let mut child = Command::new(launch.program)
            .args(launch.args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .expect("cargo builds the examples with the tests");
        let mut stdin = child.stdin.take().unwrap();
        for line in launch.lines {
            writeln!(stdin, "{line}").unwrap();
        }
        let mut log = Log::new(dir, epoch);
        log.open(DEMO, &id, dir, None);
        let mut sends = Sends::default();
        sends.again(None, 0);
        Chat {
            adapter,
            stdout: BufReader::new(child.stdout.take().unwrap()).lines(),
            child,
            stdin,
            log,
            sends,
            tracker: Tracker::default(),
        }
    }

    fn op(&mut self, op: Op) {
        for line in self.adapter.op(&op).unwrap().write {
            writeln!(self.stdin, "{line}").unwrap();
        }
    }

    fn send(&mut self, id: &str, text: &str) {
        let row = proto::user_message(text, &[], Some(id)).unwrap();
        self.sends.give(id, &row, 0);
        while let Some(Next::Lines(rows)) = self.sends.next(true, 0) {
            rows.into_iter().for_each(|row| self.op(claude::say(row)));
        }
    }

    fn rows(&mut self, step: Step) -> Vec<Value> {
        let rows = step.rows.iter().map(|r| serde_json::from_str(r).unwrap());
        let rows: Vec<Value> = rows.map(|r| self.log.row(r, 1).unwrap()).collect();
        for row in &rows {
            self.tracker.observe(row);
            self.sends.heard(row);
        }
        rows
    }

    /// Until the turn is over; every call it asks about gets `answer`.
    fn turn(&mut self, answer: Answer) -> Vec<Value> {
        let mut all = Vec::new();
        loop {
            let line = self.stdout.next().transpose().unwrap();
            let gone = line.is_none();
            let step = match line {
                Some(line) => self.adapter.line(&line),
                None => self.adapter.ended(Some(1)),
            };
            for call in &step.calls {
                self.tracker.observe(&asks::card(call));
                assert_eq!(self.tracker.status(), Status::Blocked);
                let (call, answer) = (call.id.clone(), answer.clone());
                self.tracker.observe(&proto::resolved(&call));
                self.op(Op::Answer { call, answer });
            }
            all.extend(self.rows(step));
            if gone || all.last().is_some_and(|r| r["type"] == "result") {
                return all;
            }
        }
    }

    fn end(mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn no() -> Answer {
    Answer::Deny { why: "no".into() }
}

#[test]
fn a_session_of_another_provider_goes_on_after_a_restart() {
    let dir = std::env::temp_dir().join(format!("deck-demo-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let id = || "0c3b1a52-0000-4000-8000-000000000001".to_string();
    let end = |rows: &[Value]| Outcome::of(rows.last().unwrap());

    let mut chat = Chat::open(&dir, "1", Session::New { id: id() }, "demo-small");
    chat.send("m-1", "hello");
    let rows = chat.turn(no());
    assert_eq!(end(&rows), Some(Outcome::Completed));
    assert!(chat.sends.is_empty(), "its echo took the message");
    assert_eq!(chat.tracker.status(), Status::Idle);
    assert_eq!(chat.tracker.session_id, Some(id()));
    chat.op(Op::Model("demo-large".into()));
    chat.send("m-2", "tool git push");
    let rows = chat.turn(no());
    assert_eq!(rows.last().unwrap()[REFUSED_TOOLS][0], "Bash");
    chat.send("m-3", "die");
    let rows = chat.turn(no());
    assert_eq!(end(&rows), Some(Outcome::Lost), "never without an end");
    chat.end();

    // The next host: whose it is stands in the file.
    let native = head(&dir, &id())
        .filter(|h| h.provider == DEMO)
        .unwrap()
        .native;
    let mut chat = Chat::open(
        &dir,
        "2",
        Session::Resume { id: id(), native },
        "demo-large",
    );
    chat.send("m-4", "again");
    chat.turn(no());
    chat.end();

    // What Deck shows is read as Claude's is.
    let text = std::fs::read_to_string(dir.join(format!("{}.jsonl", id()))).unwrap();
    let words = ["demo-small: hello", "it refused", "demo-large: again"];
    let at: Vec<usize> = words.iter().map(|w| text.find(w).expect(w)).collect();
    assert!(at.is_sorted());
    assert_eq!(
        deck_agent::meter::last_reply(&text).as_deref(),
        Some(words[2])
    );
    std::fs::remove_dir_all(dir).unwrap();
}
