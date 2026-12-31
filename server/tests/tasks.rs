//! Tasks on a real server with the demo provider (ADR 0018, #134): its panes,
//! their hosts and programs, all below a folder of its own. No account, no
//! network, and what answers to `claude` here is the demo's program too.
//!
//! It takes `fake_agent`: `cargo build -p deck-agent --example fake_agent`.

use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use deck_work::task;
use serde_json::{json, Value};

/// How the node is (ADR 0020), on the same server.
#[path = "tasks/health.rs"]
mod health;

struct Server {
    dir: PathBuf,
    child: Child,
}

#[cfg(windows)]
fn dial(socket: &Path) -> std::io::Result<impl Read + Write> {
    let pipe = format!(r"\\.\pipe\{}", socket.display());
    std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open(pipe)
}
#[cfg(unix)]
fn dial(socket: &Path) -> std::io::Result<impl Read + Write> {
    std::os::unix::net::UnixStream::connect(socket)
}

fn until<T>(what: &str, mut look: impl FnMut() -> Option<T>) -> T {
    let begun = Instant::now();
    loop {
        if let Some(found) = look() {
            return found;
        }
        assert!(begun.elapsed() < Duration::from_secs(60), "not yet: {what}");
        std::thread::sleep(Duration::from_millis(100));
    }
}

fn runs(pid: &str) -> bool {
    let filter = format!("PID eq {pid}");
    let (program, args) = match cfg!(windows) {
        true => ("tasklist", ["/NH", "/FI", &filter]),
        false => ("ps", ["-ostat=,pid=", "-p", pid]),
    };
    let out = Command::new(program).args(args).output().unwrap();
    let out = String::from_utf8_lossy(&out.stdout).into_owned();
    out.contains(pid) && !out.trim().starts_with('Z')
}

impl Server {
    fn start(name: &str) -> Server {
        let dir = std::env::temp_dir().join(format!("deck-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let (bin, config) = (dir.join("bin"), dir.join("config/deck-server-dev"));
        for d in [&bin, &config, &dir.join("home"), &dir.join("work")] {
            std::fs::create_dir_all(d).unwrap();
        }
        let exe = std::env::consts::EXE_SUFFIX;
        let server = Path::new(env!("CARGO_BIN_EXE_deck-server"));
        let demo = server
            .with_file_name("examples")
            .join(format!("fake_agent{exe}"));
        std::fs::copy(&demo, bin.join(format!("claude{exe}"))).expect("fake_agent is not built");
        let write = |name: &str, v: Value| std::fs::write(config.join(name), v.to_string());
        write("orchestra.json", json!({ "tasks": true })).unwrap();
        let demo = json!({ "enabled": true, "program": demo });
        write(
            "providers.json",
            json!({ "v": 1, "providers": { "demo": demo } }),
        )
        .unwrap();
        let child = Server::spawn(&dir);
        let s = Server { dir, child };
        until("the server", || s.ask("deck.task.list", json!({})).ok());
        s
    }

    /// A server on what is below `dir`.
    fn spawn(dir: &Path) -> Child {
        let (bin, server) = (dir.join("bin"), env!("CARGO_BIN_EXE_deck-server"));
        let path = std::env::var_os("PATH").unwrap_or_default();
        let path = std::iter::once(bin).chain(std::env::split_paths(&path));
        let log = std::fs::File::options()
            .create(true)
            .append(true)
            .open(dir.join("log"))
            .unwrap();
        let mut command = Command::new(server);
        for (name, _) in std::env::vars() {
            let not_ours = ["HERDR", "DECK", "CLAUDE", "ANTHROPIC"];
            if not_ours.iter().any(|p| name.starts_with(p)) {
                command.env_remove(name);
            }
        }
        for (name, to) in [
            ("XDG_CONFIG_HOME", "config"),
            ("XDG_STATE_HOME", "state"),
            ("HOME", "home"),
            ("USERPROFILE", "home"),
            ("APPDATA", "home"),
            ("LOCALAPPDATA", "home"),
        ] {
            command.env(name, dir.join(to));
        }
        command
            .arg("--foreground")
            .env("PATH", std::env::join_paths(path).unwrap())
            .current_dir(dir)
            .stdin(Stdio::null())
            .stdout(log.try_clone().unwrap())
            .stderr(log)
            .spawn()
            .unwrap()
    }

    /// The server is gone at once; its hosts are not. Then a new one.
    fn killed(&mut self) {
        self.child.kill().unwrap();
        self.child.wait().unwrap();
        self.child = Server::spawn(&self.dir);
        until("the next server", || {
            self.ask("deck.task.list", json!({})).ok()
        });
    }

    fn data(&self) -> PathBuf {
        self.dir.join("config/deck-server-dev")
    }

    fn ask(&self, method: &str, params: Value) -> Result<Value, String> {
        let mut to = dial(&self.data().join("herdr.sock")).map_err(|e| e.to_string())?;
        let line = json!({ "id": "test", "method": method, "params": params });
        writeln!(to, "{line}").map_err(|e| e.to_string())?;
        let mut reply = String::new();
        let read = BufReader::new(to).read_line(&mut reply);
        read.map_err(|e| e.to_string())?;
        let mut reply: Value = serde_json::from_str(&reply).map_err(|e| e.to_string())?;
        match reply["error"].is_null() {
            true => Ok(reply["result"].take()),
            false => Err(reply["error"].to_string()),
        }
    }

    fn told(&self, method: &str, params: Value) -> Value {
        let said = self.ask(method, params);
        said.unwrap_or_else(|e| panic!("{method}: {e}"))
    }

    fn task(&self, id: &str) -> Value {
        self.told("deck.task.show", json!({ "id": id }))["task"].take()
    }

    fn chat(&self, pane: &str) -> Option<Value> {
        let all = self.told("deck.agent.list", json!({}));
        let mut all = all["agents"].as_array().unwrap().iter();
        let its = |a: &&Value| a["pane_id"] == pane && a["connected"] == true;
        all.find(its).cloned()
    }

    fn send(&self, pane: &str, text: &str) {
        let send = json!({ "pane_id": pane, "text": text });
        self.told("deck.agent.send", send);
    }

    /// The rows of a session, as its file has them.
    fn rows(&self, session: &str) -> Vec<Value> {
        let file = self.data().join(format!("sessions/{session}.jsonl"));
        let text = std::fs::read_to_string(file).unwrap_or_default();
        let rows = text.lines().filter_map(|l| serde_json::from_str(l).ok());
        rows.collect()
    }

    /// What the session's program was given, and took.
    fn given(&self, session: &str) -> Vec<String> {
        let rows = self.rows(session).into_iter();
        let rows = rows.filter(|r| r["type"] == "user");
        rows.map(|r| r["message"]["content"].to_string()).collect()
    }

    /// The mark that the shells of the task's attempt have.
    fn mark(&self, id: &str) -> String {
        let file = self.data().join("tasks").join(task::file_name(id));
        let text = std::fs::read(file).unwrap();
        let task: task::Task = serde_json::from_slice(&text).unwrap();
        let a = task.attempt.unwrap();
        task::mark(&self.data(), id, a.n, &a.token)
    }

    /// The task's attempt `n` works.
    fn works(&self, id: &str, n: u64) -> Value {
        let running = || {
            let task = self.task(id);
            // Nothing new starts on a machine that is short of memory.
            let why = task["wait"]["what"].as_str();
            let full = why.is_some_and(|w| w.contains("overloaded"));
            let a = &task["attempt"];
            let there = task["at"] == "running" && a["n"] == n;
            (there || full).then(|| there.then(|| a.clone()))
        };
        for _ in 0..600 {
            if let Some(a) = until(&format!("attempt {n} of {id}"), running) {
                return a;
            }
            std::thread::sleep(Duration::from_secs(1));
        }
        panic!("this machine is too full to test on");
    }

    /// A chat on the demo that became a task: its pane and the task.
    fn task_here(&self, goal: &str) -> (String, String) {
        let made = self.told(
            "workspace.create",
            json!({ "cwd": self.dir.join("work"), "label": "w", "env": { "DECK_PROVIDER": "demo" } }),
        );
        let pane = made["root_pane"]["pane_id"].as_str().unwrap().to_string();
        until("the chat", || self.chat(&pane));
        self.send(&pane, "planted-in-the-chat");
        // (It has a name for others from its first turn on.)
        let first = until("its session", || {
            let chat = self.chat(&pane)?;
            chat["session_id"].as_str().map(str::to_string)
        });
        until("its words", || {
            (!self.given(&first).is_empty()).then_some(())
        });
        let cwd = self.dir.join("work");
        let open = json!({ "pane": pane, "here": true, "cwd": cwd, "title": "Main", "goal": goal });
        let id = self.told("deck.task.open", open);
        let id = id["task"]["id"].as_str().unwrap().to_string();
        // The same conversation, and its program under a mark.
        let a = until("a marked program", || {
            let a = self.task(&id)["attempt"].take();
            (a["unmarked"] != true).then_some(a)
        });
        assert_eq!((&a["n"], a["session"].as_str()), (&json!(1), Some(&*first)));
        (pane, id)
    }

    /// The task goes to the demo's `model`: its sessions before and after.
    fn hand_over(&self, id: &str, model: &str) -> (String, String) {
        let task = self.task(id);
        let (rev, first) = (&task["rev"], &task["attempt"]["session"]);
        let to = json!({ "provider": "demo", "model": model });
        let handover = json!({ "id": id, "rev": rev, "to": to, "why": "a test" });
        self.told("deck.task.handover", handover);
        let next = self.works(id, 2);
        assert_eq!(next["pane"], task["attempt"]["pane"], "the same chat");
        assert_ne!(&next["session"], first);
        let word = |v: &Value| v.as_str().unwrap().to_string();
        (word(first), word(&next["session"]))
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        // The hosts outlive their server: with their panes they go.
        let all = self.ask("pane.list", json!({})).unwrap_or_default();
        for pane in all["panes"].as_array().into_iter().flatten() {
            let _ = self.ask("pane.close", json!({ "pane_id": pane["pane_id"] }));
        }
        if cfg!(windows) {
            let pid = self.child.id().to_string();
            let end = ["/F", "/T", "/PID", &pid];
            drop(Command::new("taskkill").args(end).output());
        }
        let _ = self.child.kill();
        let _ = self.child.wait();
        if std::thread::panicking() {
            let log = std::fs::read_to_string(self.dir.join("log")).unwrap_or_default();
            eprintln!("{}\n{log}", self.dir.display());
        } else {
            let _ = std::fs::remove_dir_all(&self.dir);
        }
    }
}

#[test]
fn a_chat_becomes_a_task_and_changes_hands() {
    let s = Server::start("hands");
    let (pane, id) = s.task_here("ship the goal");
    let first = s.task(&id)["attempt"]["session"].clone();
    let first = first.as_str().unwrap();

    // It leaves a shell, and a file nobody committed.
    s.send(&pane, "linger now");
    let shell = until("a shell", || {
        let rows = s.rows(first).into_iter();
        let said = rows.map(|r| r["message"]["content"].to_string());
        let mut pids = said.filter_map(|t| {
            let (_, pid) = t.split_once("left ")?;
            let pid: String = pid.chars().take_while(char::is_ascii_digit).collect();
            Some(pid).filter(|p| !p.is_empty())
        });
        pids.next_back()
    });
    assert!(runs(&shell));
    let draft = s.dir.join("work/draft.txt");
    std::fs::write(&draft, "half done").unwrap();

    let (_, second) = s.hand_over(&id, "demo-small");
    assert!(!runs(&shell), "what the attempt before left is gone");
    assert_eq!(std::fs::read_to_string(draft).unwrap(), "half done");
    let rows = until("an answer of the model it was given to", || {
        let rows = s.rows(&second);
        let said = json!(rows).to_string().contains("demo-small: ");
        said.then_some(rows)
    });
    let given = s.given(&second);
    assert_eq!(given.len(), 1, "{given:?}");
    assert!(given[0].contains("ship the goal"), "{}", given[0]);
    let all = json!(rows).to_string();
    assert!(
        !all.contains("planted-in-the-chat"),
        "not what the one before heard"
    );

    // Its tab is closed, and its space with it: the task goes on in another
    // one, of a plain folder and then of a checkout.
    let mut pane = pane;
    for n in [3, 4] {
        if n == 4 {
            let git = |args: &[&str]| {
                let mut git = Command::new("git");
                let git = git.args(["-c", "user.name=t", "-c", "user.email=t@example.com"]);
                let out = git.args(args).current_dir(s.dir.join("work")).output();
                assert!(out.unwrap().status.success(), "{args:?}");
            };
            git(&["init", "-q"]);
            git(&["commit", "-q", "--allow-empty", "-m", "first"]);
        }
        s.told("pane.close", json!({ "pane_id": pane }));
        let next = s.works(&id, n);
        let its = next["pane"].as_str().unwrap().to_string();
        assert_ne!(its, pane);
        pane = its;
    }
    // The user goes back to the first conversation in it: it is the attempt's now.
    let back = json!({ "pane_id": pane, "session_id": first });
    s.told("deck.agent.resume", back);
    until("the conversation the user took", || {
        let there = s.chat(&pane)?["session_id"] == first;
        (there && s.task(&id)["attempt"]["session"] == first).then_some(())
    });
    let all = s.told("pane.list", json!({}))["panes"].take();
    assert_eq!(
        all.as_array().unwrap().len(),
        1,
        "no pane is left over: {all}"
    );
}

#[test]
fn both_reports_come_once_over_a_change_of_hands() {
    let s = Server::start("workers");
    let (pane, id) = s.task_here("lead");
    // It is in a turn: what comes meanwhile is not taken before the change.
    s.send(&pane, "hang on");
    until("a turn", || {
        (s.chat(&pane)?["status"] == "working").then_some(())
    });
    let demo = json!({ "provider": "demo", "account": null, "model": "demo-large" });
    let mut panes = Vec::new();
    for name in ["one", "two"] {
        let goal = format!("goal-{name}");
        // (Two do not write in one folder at a time.)
        let own = s.dir.join(name);
        std::fs::create_dir(&own).unwrap();
        let open = json!({ "mark": s.mark(&id), "id": name, "cwd": own,
            "title": name, "goal": goal, "fixed": demo });
        s.told("deck.task.open", open);
        let a = s.works(&format!("{id}/{name}"), 1);
        let (own, session) = (a["pane"].as_str().unwrap(), a["session"].as_str().unwrap());
        assert_ne!(own, pane, "a pane of its own");
        let given = until("its brief", || {
            Some(s.given(session)).filter(|g| !g.is_empty())
        });
        assert!(given.len() == 1 && given[0].contains(&goal), "{given:?}");
        assert_eq!(s.chat(own).unwrap()["started_by"].as_str(), Some(&*pane));
        panes.push(own.to_string());
    }
    let (first, second) = s.hand_over(&id, "demo-large");
    let given = || [s.given(&first), s.given(&second)].concat();
    // (`<pane> turn <n> completed (event <id>)`, several in a line.)
    let reports = |of: &str| {
        let all = given().join(" ").replace(';', " ");
        all.matches(&format!(" {of} ")).count()
    };
    for own in &panes {
        until("its report", || (reports(own) > 0).then_some(()));
    }
    // Longer than after which one that was not taken is sent again.
    std::thread::sleep(Duration::from_secs(12));
    for own in &panes {
        assert_eq!(reports(own), 1, "{own} {:?}", given());
    }
}

/// #143: what was begun when the server was killed is known to the next one,
/// and the attempt after it does not do it again before somebody looked.
#[test]
#[ignore = "kills a server: run by the owner, with tools/orch-check --server"]
fn a_push_cut_by_a_killed_server_is_not_made_twice() {
    let mut s = Server::start("killed");
    let (pane, id) = s.task_here("ship the goal");
    let push = "tool git push https://git.example.com/acme/shop.git work";
    s.send(&pane, push);
    let effect = |s: &Server| {
        let state = s.task(&id)["effects"][0]["state"].clone();
        (!state.is_null()).then_some(state)
    };
    assert_eq!(until("the push", || effect(&s)), "begun");
    let session = s.task(&id)["attempt"]["session"].clone();

    s.killed();
    until("the chat", || s.chat(&pane));
    let a = s.task(&id)["attempt"].take();
    assert_eq!((&a["n"], &a["session"]), (&json!(1), &session));

    let (_, second) = s.hand_over(&id, "demo-small");
    assert_eq!(effect(&s).unwrap(), "unknown");
    let answers = |text: &str| json!(s.rows(&second)).to_string().matches(text).count();
    let refused = |n: usize| {
        s.send(&pane, push);
        until("an answer", || (answers("it refused") >= n).then_some(()));
    };
    refused(1);
    let looked = json!({ "id": id, "effect": "E1", "done": true, "proof": "the branch is there" });
    s.told("deck.task.effect", looked);
    refused(2);
    assert_eq!(answers("it ran"), 0);
    assert_eq!(s.task(&id)["effects"].as_array().unwrap().len(), 1);
}

/// #143, LEAK: what a server answers an agent of one project has no word of a
/// private one, and neither has its log.
#[test]
#[ignore = "asks a server of its own: run by the owner, with tools/orch-check --server"]
fn no_reply_to_another_project_has_a_word_of_a_private_one() {
    const PRIVATE: &str = "orchid budget nine nine two one";
    let s = Server::start("private");
    let orchid = s.dir.join("orchid");
    std::fs::create_dir(&orchid).unwrap();
    let rules = json!({ "v": 1, "projects": { orchid.to_string_lossy(): { "data": "private" } } });
    std::fs::write(s.data().join("policy.json"), rules.to_string()).unwrap();
    let id = "5b2f7c1e-0000-4000-8000-0000000000bb";
    let open = json!({ "id": id, "cwd": orchid, "title": PRIVATE, "goal": PRIVATE,
        "accept": [PRIVATE] });
    s.told("deck.task.open", open);
    let note = json!({ "id": id, "kind": "fact", "text": PRIVATE });
    s.told("deck.task.note", note);
    let (_, own) = s.task_here("ship the goal");

    // The user sees it, so it is there to be seen.
    let words = |v: &str| v.contains(PRIVATE) || v.contains("orchid");
    let shown = s.told("deck.task.show", json!({ "id": id }));
    assert!(words(&shown.to_string()) && shown["task"]["class"] == "private");
    let listed = s.told("deck.task.list", json!({})).to_string();
    assert!(words(&listed) && listed.contains(id));

    let mark = s.mark(&own);
    let ask = |method: &str, mut params: Value| {
        params["mark"] = json!(mark);
        let said = s.ask(method, params);
        let text = match &said {
            Ok(v) => v.to_string(),
            Err(e) => e.clone(),
        };
        assert!(!words(&text), "{method}: {text}");
        said
    };
    let list = ask("deck.task.list", json!({})).unwrap().to_string();
    assert!(list.contains(&own) && !list.contains(id), "{list}");
    ask("deck.task.show", json!({ "mine": true })).unwrap();
    for method in ["show", "brief", "route", "kit", "holds"] {
        let said = ask(&format!("deck.task.{method}"), json!({ "id": id }));
        assert!(said.is_err(), "{method}: {said:?}");
    }
    for (method, more) in [
        ("note", json!({ "kind": "fact", "text": "me too" })),
        ("done", json!({ "result": "mine" })),
        ("cancel", json!({})),
    ] {
        let mut params = more;
        params["id"] = json!(id);
        let said = ask(&format!("deck.task.{method}"), params);
        assert!(said.is_err(), "{method}: {said:?}");
    }
    ask("deck.harness.find", json!({ "text": PRIVATE })).unwrap();
    ask("deck.role.list", json!({})).unwrap();
    ask("deck.learn.list", json!({})).unwrap();

    let own_logs = std::fs::read_dir(s.data())
        .unwrap()
        .flatten()
        .map(|e| e.path());
    let own_logs = own_logs.filter(|p| p.to_string_lossy().contains(".log"));
    for log in own_logs.chain([s.dir.join("log")]) {
        let text = std::fs::read(&log).unwrap();
        let text = String::from_utf8_lossy(&text);
        assert!(!text.contains(PRIVATE), "{}", log.display());
    }
}
