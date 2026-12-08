//! The task engine (OR-02) against the deterministic fake agent and a
//! scripted stream. No account, network or money.
//!
//! The test host keeps the stream's backlog the way deck-server does
//! (`deck_agent::Backlog`: cut back at each turn's result), so a session
//! opened later (after a restart) reads what a real one would, then the
//! live stream.

mod common;

use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use common::{fake_agent, temp_dir};
use deck_agent::Op;
use deck_runtime::agent::billing::{BillingMode, BillingState, ExtraUsage};
use deck_runtime::agent::pipe::{PipeConfig, PipeTransport};
use deck_runtime::agent::{ClaudeSession, Recv, Transport, TurnOutcome};
use deck_runtime::store::{AppendFault, Fault};
use deck_runtime::task::*;
use serde_json::{json, Value};

const IDENTITY: &str = "acct-0123456789abcdef";

/// One agent stream shared by every session the host opens.
struct Hub {
    source: Box<dyn Transport>,
    /// Every event read, for sessions open at the time.
    history: Vec<Recv>,
    /// What a session opened now gets first.
    backlog: deck_agent::Backlog,
    epoch: String,
    sent: Vec<Op>,
    closed: bool,
}

impl Hub {
    fn read(&mut self, timeout: Duration) -> Recv {
        let r = self.source.recv(timeout);
        if let Recv::Event { epoch, seq, msg } = &r {
            if *epoch != self.epoch {
                self.epoch = epoch.clone();
                self.backlog = deck_agent::Backlog::default();
            }
            self.backlog.push(*seq, msg);
            self.history.push(r.clone());
        }
        r
    }
}

struct HubTransport {
    hub: Arc<Mutex<Hub>>,
    cursor: usize,
    replay: VecDeque<Recv>,
}

/// Reads the agent's stream for `d` with no session open, as the server
/// does while the orchestrator is down.
fn pump(host: &TestHost, d: Duration) {
    let end = Instant::now() + d;
    while Instant::now() < end {
        host.hub.lock().unwrap().read(Duration::from_millis(20));
    }
}

impl Transport for HubTransport {
    fn send(&mut self, op: &Op) -> Result<(), String> {
        let mut h = self.hub.lock().unwrap();
        if h.closed {
            return Err("the agent host is not connected".into());
        }
        h.sent.push(op.clone());
        h.source.send(op)
    }

    fn recv(&mut self, timeout: Duration) -> Recv {
        if let Some(r) = self.replay.pop_front() {
            return r;
        }
        let mut h = self.hub.lock().unwrap();
        if self.cursor < h.history.len() {
            self.cursor += 1;
            return h.history[self.cursor - 1].clone();
        }
        // Short reads so the lock is not held long.
        let r = h.read(timeout.min(Duration::from_millis(20)));
        if let Recv::Event { .. } = &r {
            self.cursor = h.history.len();
        }
        r
    }
}

#[derive(Clone)]
struct TestHost {
    hub: Arc<Mutex<Hub>>,
    billing: Arc<Mutex<BillingState>>,
    /// `open` fails (the session is gone).
    gone: Arc<Mutex<bool>>,
    /// Panes reserved for an operation, and by whom.
    reserved: Arc<Mutex<std::collections::HashMap<String, String>>>,
}

impl Host for TestHost {
    type Session = ClaudeSession<HubTransport>;

    fn open(&self, _pane: &str) -> Result<Self::Session, String> {
        if *self.gone.lock().unwrap() {
            return Err("no such pane".into());
        }
        let h = self.hub.lock().unwrap();
        let replay = h
            .backlog
            .since(None)
            .into_iter()
            .map(|e| Recv::Event {
                epoch: h.epoch.clone(),
                seq: e.seq,
                msg: serde_json::from_str(&e.msg).unwrap(),
            })
            .collect();
        Ok(ClaudeSession::new(HubTransport {
            hub: self.hub.clone(),
            cursor: h.history.len(),
            replay,
        }))
    }

    fn billing(&self, _pane: &str, identity: Option<&str>) -> Result<BillingState, String> {
        let mut b = self.billing.lock().unwrap().clone();
        if identity.is_some_and(|i| Some(i) != b.identity.as_deref()) {
            b.mode = BillingMode::Refused;
            b.reasons.push("another account".into());
        }
        Ok(b)
    }

    fn begin(&self, pane: &str, task: &str) -> Result<(), String> {
        let mut r = self.reserved.lock().unwrap();
        match r.get(pane) {
            Some(owner) if owner != task => Err(format!("{owner} runs in the pane")),
            _ => {
                r.insert(pane.to_string(), task.to_string());
                Ok(())
            }
        }
    }

    fn end(&self, pane: &str, task: &str) {
        let mut r = self.reserved.lock().unwrap();
        if r.get(pane).is_some_and(|o| o == task) {
            r.remove(pane);
        }
    }
}

fn subscription() -> BillingState {
    BillingState {
        mode: BillingMode::Subscription,
        reasons: vec![],
        plan: Some("pro".into()),
        identity: Some(IDENTITY.into()),
        extra_usage: ExtraUsage::Off,
        resets_at_ms: None,
        agent_version: Some("2.1.336".into()),
    }
}

fn host_over(source: Box<dyn Transport>) -> TestHost {
    TestHost {
        hub: Arc::new(Mutex::new(Hub {
            source,
            history: Vec::new(),
            backlog: deck_agent::Backlog::default(),
            epoch: String::new(),
            sent: Vec::new(),
            closed: false,
        })),
        billing: Arc::new(Mutex::new(subscription())),
        gone: Arc::new(Mutex::new(false)),
        reserved: Arc::default(),
    }
}

struct Fake {
    dir: PathBuf,
    log: PathBuf,
}

impl Fake {
    fn start(name: &str, turns: Value) -> (Fake, TestHost) {
        let dir = temp_dir(name);
        let scenario = dir.join("scenario.json");
        let log = dir.join("agent.log");
        std::fs::write(
            &scenario,
            json!({
                "auth_status": {"loggedIn": true, "authMethod": "claude.ai", "apiProvider": "firstParty",
                                "subscriptionType": "pro", "email": "user@example.com",
                                "loginExpiresAt": "2099-01-01T00:00:00.000Z"},
                "account": {"email": "user@example.com", "subscriptionType": "Claude Pro"},
                "version": "2.1.336",
                "turns": turns,
            })
            .to_string(),
        )
        .unwrap();
        let t = PipeTransport::start(
            PipeConfig {
                program: fake_agent(),
                cwd: dir.clone(),
                env: vec![
                    ("FAKE_AGENT_SCENARIO".into(), scenario.display().to_string()),
                    ("FAKE_AGENT_LOG".into(), log.display().to_string()),
                ],
                env_remove: Vec::new(),
            },
            "11111111-1111-4111-8111-111111111111",
            false,
        )
        .unwrap();
        let host = host_over(Box::new(t));
        wait_idle(&host);
        (Fake { dir, log }, host)
    }

    fn user_messages(&self) -> Vec<String> {
        std::fs::read_to_string(&self.log)
            .unwrap_or_default()
            .lines()
            .filter_map(|l| l.strip_prefix("IN "))
            .filter_map(|l| serde_json::from_str::<Value>(l).ok())
            .filter(|v| v["type"] == "user")
            .map(|v| user_text(&v["message"]["content"]))
            .collect()
    }

    fn store(&self) -> PathBuf {
        self.dir.join("tasks")
    }
}

fn user_text(content: &Value) -> String {
    match content {
        Value::String(s) => s.clone(),
        Value::Array(parts) => parts
            .iter()
            .filter_map(|p| p["text"].as_str())
            .collect::<Vec<_>>()
            .join(""),
        _ => String::new(),
    }
}

/// Waits until the agent answered `initialize`.
fn wait_idle(host: &TestHost) {
    use deck_runtime::agent::{AgentSession, SessionStatus};
    let mut s = host.open("p").unwrap();
    let end = Instant::now() + Duration::from_secs(20);
    while s.status() != SessionStatus::Idle {
        assert!(Instant::now() < end, "the fake agent did not start");
        s.next_event(Duration::from_millis(50));
    }
}

fn wait_for(engine: &Engine<TestHost>, id: &str, what: &str, done: impl Fn(&Task) -> bool) -> Task {
    let end = Instant::now() + Duration::from_secs(30);
    loop {
        let t = engine.get(id).unwrap();
        if done(&t) {
            return t;
        }
        assert!(Instant::now() < end, "waited for {what}; task is {t:#?}");
        std::thread::sleep(Duration::from_millis(20));
    }
}

fn settled(t: &Task) -> bool {
    t.state.turn_in_flight().is_none()
}

fn limits() -> Limits {
    Limits {
        max_turns: 3,
        max_duration_ms: 60_000,
        turn_timeout_ms: 30_000,
    }
}

#[test]
fn a_task_runs_to_an_answer_the_user_reviews() {
    let (fake, host) = Fake::start(
        "task-happy",
        json!([[{"$tool": "Bash"}, {"$text": "file written"}]]),
    );
    let engine = Engine::open(fake.store(), host.clone()).unwrap();
    let t = engine
        .create("p", Some("ws".into()), "write the file", limits())
        .unwrap();
    assert_eq!(t.state, TaskState::Queued);
    assert_eq!(t.spec.identity, IDENTITY);
    let t = engine.start(&t.spec.id, t.version).unwrap();
    assert!(matches!(t.state, TaskState::Running { .. }), "{t:?}");
    let t = wait_for(&engine, &t.spec.id, "the answer", settled);
    assert_eq!(
        t.state,
        TaskState::Done {
            answer: "file written".into(),
            review: Review::Unreviewed
        }
    );
    // A finished answer is not a met goal: it waits for the user.
    assert!(!t.state.is_final());
    assert_eq!(t.turns.len(), 1);
    assert!(matches!(
        t.turns[0].outcome,
        Some(TurnOutcome::Completed { .. })
    ));
    assert!(t.config_version.is_some());
    assert!(t
        .events
        .iter()
        .any(|e| e.kind == "tool" && e.detail == "Bash"));
    // Exactly the goal reached the agent, once.
    assert_eq!(fake.user_messages().len(), 1);
    assert!(fake.user_messages()[0].contains("write the file"));
    // A stale version is refused; the current one is taken.
    assert!(matches!(
        engine.review(&t.spec.id, t.version - 1, true),
        Err(TaskError::Conflict { .. })
    ));
    let t = engine.review(&t.spec.id, t.version, true).unwrap();
    assert!(t.state.is_final());
    // The state survives a reopen, from the snapshot and the journal.
    let before = engine.list();
    engine.shutdown();
    let engine = Engine::open(fake.store(), host).unwrap();
    assert_eq!(engine.list(), before);
}

#[test]
fn one_start_wins_and_one_operation_runs_per_session() {
    let (fake, host) = Fake::start(
        "task-concurrent",
        json!([[{"$text": "working"}, {"$sleep_ms": 1500}, {"$text": "ok"}]]),
    );
    let engine = Engine::open(fake.store(), host).unwrap();
    let a = engine.create("p", None, "job a", limits()).unwrap();
    let b = engine.create("p", None, "job b", limits()).unwrap();
    let results: Vec<_> = std::thread::scope(|s| {
        let h: Vec<_> = (0..4)
            .map(|_| s.spawn(|| engine.start(&a.spec.id, a.version)))
            .collect();
        h.into_iter().map(|h| h.join().unwrap()).collect()
    });
    let ok = results.iter().filter(|r| r.is_ok()).count();
    assert_eq!(ok, 1, "{results:?}");
    assert!(results
        .iter()
        .filter_map(|r| r.as_ref().err())
        .all(|e| matches!(e, TaskError::Conflict { .. } | TaskError::Busy(_))));
    // Another task in the same session waits its turn.
    let r = engine.start(&b.spec.id, b.version);
    assert!(
        matches!(r, Err(TaskError::Busy(_))),
        "{r:?}; a is {:?}",
        engine.get(&a.spec.id).map(|t| (t.state, t.events))
    );
    wait_for(&engine, &a.spec.id, "a to end", settled);
    assert_eq!(fake.user_messages().len(), 1);
    assert_eq!(engine.get(&b.spec.id).unwrap().state, TaskState::Queued);
    engine.shutdown();
}

#[test]
fn cancel_before_and_during_a_turn() {
    let (fake, host) = Fake::start(
        "task-cancel",
        json!([[{"$tool": "Read"}, {"$wait_interrupt": true}]]),
    );
    let engine = Engine::open(fake.store(), host).unwrap();
    let q = engine.create("p", None, "never sent", limits()).unwrap();
    let q = engine.cancel(&q.spec.id, q.version).unwrap();
    assert_eq!(q.state, TaskState::Cancelled { confirmed: true });

    let t = engine.create("p", None, "long job", limits()).unwrap();
    let t = engine.start(&t.spec.id, t.version).unwrap();
    wait_for(&engine, &t.spec.id, "the turn to start", |t| {
        t.events.iter().any(|e| e.detail == "Read")
    });
    let t = engine.get(&t.spec.id).unwrap();
    let t = engine.cancel(&t.spec.id, t.version).unwrap();
    assert!(matches!(t.state, TaskState::Cancelling { .. }));
    let t = wait_for(&engine, &t.spec.id, "the interrupt", settled);
    assert_eq!(t.state, TaskState::Cancelled { confirmed: true });
    assert_eq!(t.turns[0].outcome, Some(TurnOutcome::Interrupted));
    assert_eq!(fake.user_messages(), vec!["long job".to_string()]);
    // A cancelled task takes no more commands.
    assert!(matches!(
        engine.start(&t.spec.id, t.version),
        Err(TaskError::InvalidState(_))
    ));
    engine.shutdown();
}

#[test]
fn a_turn_past_its_time_limit_is_interrupted_and_fails() {
    let (fake, host) = Fake::start(
        "task-timeout",
        json!([[{"$tool": "Read"}, {"$wait_interrupt": true}]]),
    );
    let engine = Engine::open(fake.store(), host).unwrap();
    let t = engine
        .create(
            "p",
            None,
            "slow job",
            Limits {
                turn_timeout_ms: 500,
                ..limits()
            },
        )
        .unwrap();
    engine.start(&t.spec.id, t.version).unwrap();
    let t = wait_for(&engine, &t.spec.id, "the timeout", settled);
    assert!(
        matches!(&t.state, TaskState::Failed { reason } if reason.contains("time limit")),
        "{t:?}"
    );
    assert_eq!(fake.user_messages().len(), 1);
    engine.shutdown();
}

#[test]
fn subscription_and_local_limits_stop_new_turns() {
    let (fake, host) = Fake::start(
        "task-limits",
        json!([[
            {"type":"rate_limit_event","rate_limit_info":{"status":"rejected","resetsAt":4_102_444_800u64}},
            {"type":"assistant","error":"rate_limit","message":{"role":"assistant","content":[{"type":"text","text":"You've hit your session limit"}]}},
            {"$result": {"subtype":"success","is_error":true,"api_error_status":429}}
        ], [{"$text": "continued"}]]),
    );
    let engine = Engine::open(fake.store(), host.clone()).unwrap();
    let t = engine
        .create(
            "p",
            None,
            "big job",
            Limits {
                max_turns: 2,
                ..limits()
            },
        )
        .unwrap();
    engine.start(&t.spec.id, t.version).unwrap();
    let t = wait_for(&engine, &t.spec.id, "the limit", settled);
    assert!(
        matches!(
            &t.state,
            TaskState::WaitingSubscription {
                resets_at_ms: Some(4_102_444_800_000),
                ..
            }
        ),
        "{t:?}"
    );
    // While billing says the limit holds, starting sends nothing.
    host.billing.lock().unwrap().mode = BillingMode::LimitReached;
    let t = engine.start(&t.spec.id, t.version).unwrap();
    assert!(matches!(t.state, TaskState::WaitingSubscription { .. }));
    assert_eq!(fake.user_messages().len(), 1);
    // Unknown billing blocks the same way; no paid fallback is tried.
    host.billing.lock().unwrap().mode = BillingMode::Unknown;
    let t = engine.start(&t.spec.id, t.version).unwrap();
    assert!(matches!(t.state, TaskState::WaitingSubscription { .. }));
    assert_eq!(fake.user_messages().len(), 1);
    // After the reset the task continues where it stopped.
    *host.billing.lock().unwrap() = subscription();
    let t = engine.start(&t.spec.id, t.version).unwrap();
    assert!(matches!(t.state, TaskState::Running { .. }));
    let t = wait_for(&engine, &t.spec.id, "the continuation", settled);
    assert!(
        matches!(&t.state, TaskState::Done { answer, .. } if answer == "continued"),
        "{t:#?}"
    );
    assert_eq!(t.turns[1].kind, TurnKind::Continue);
    assert_eq!(fake.user_messages()[1], CONTINUE_TEXT);
    // The task's own turn limit: two turns were used.
    let t2 = engine
        .create(
            "p",
            None,
            "one turn only",
            Limits {
                max_turns: 1,
                ..limits()
            },
        )
        .unwrap();
    host.billing.lock().unwrap().mode = BillingMode::LimitReached;
    let t2 = engine.start(&t2.spec.id, t2.version).unwrap();
    *host.billing.lock().unwrap() = subscription();
    assert!(matches!(t2.state, TaskState::WaitingSubscription { .. }));
    // Not sent, so not counted: it may still start once.
    assert_eq!(t2.turns.len(), 0);
    engine.shutdown();
}

#[test]
fn the_turn_limit_fails_the_task_without_sending() {
    let (fake, host) = Fake::start(
        "task-turn-limit",
        json!([[
            {"type":"rate_limit_event","rate_limit_info":{"status":"rejected"}},
            {"$result": {"subtype":"success","is_error":true,"api_error_status":429}}
        ]]),
    );
    let engine = Engine::open(fake.store(), host).unwrap();
    let t = engine
        .create(
            "p",
            None,
            "job",
            Limits {
                max_turns: 1,
                ..limits()
            },
        )
        .unwrap();
    engine.start(&t.spec.id, t.version).unwrap();
    let t = wait_for(&engine, &t.spec.id, "the limit", settled);
    assert!(
        matches!(t.state, TaskState::WaitingSubscription { .. }),
        "{t:?}"
    );
    let t = engine.start(&t.spec.id, t.version).unwrap();
    assert!(
        matches!(&t.state, TaskState::Failed { reason } if reason.contains("limit of 1 turns")),
        "{t:?}"
    );
    assert_eq!(fake.user_messages().len(), 1);
    engine.shutdown();
}

#[test]
fn a_restart_mid_turn_reattaches_without_resending() {
    let (fake, host) = Fake::start(
        "task-restart",
        json!([[{"$tool": "Read"}, {"$sleep_ms": 2000}, {"$text": "finished"}]]),
    );
    let engine = Engine::open(fake.store(), host.clone()).unwrap();
    let t = engine
        .create("p", None, "survive a restart", limits())
        .unwrap();
    engine.start(&t.spec.id, t.version).unwrap();
    wait_for(&engine, &t.spec.id, "the agent to take the turn", |t| {
        t.events.iter().any(|e| e.detail == "Read")
    });
    // The orchestrator stops mid-turn: the end is not recorded.
    engine.shutdown();
    let engine = Engine::open(fake.store(), host).unwrap();
    let t = wait_for(&engine, &t.spec.id, "the recovered end", settled);
    assert!(
        matches!(&t.state, TaskState::Done { answer, .. } if answer == "finished"),
        "{t:?}"
    );
    assert_eq!(fake.user_messages().len(), 1);
    engine.shutdown();
}

#[test]
fn a_restart_with_the_session_unreachable_waits_and_is_never_resent() {
    let (fake, host) = Fake::start(
        "task-gone",
        json!([[{"$tool": "Read"}, {"$wait_interrupt": true}], [{"$text": "again"}]]),
    );
    let engine = Engine::open(fake.store(), host.clone()).unwrap();
    let t = engine.create("p", None, "the goal", limits()).unwrap();
    engine.start(&t.spec.id, t.version).unwrap();
    wait_for(&engine, &t.spec.id, "the turn", |t| {
        t.events.iter().any(|e| e.detail == "Read")
    });
    engine.shutdown();
    *host.gone.lock().unwrap() = true;
    let engine = Engine::open(fake.store(), host.clone()).unwrap();
    let t = engine.get(&t.spec.id).unwrap();
    assert!(matches!(t.state, TaskState::Recovering { .. }), "{t:?}");
    assert!(t.events.back().is_some_and(|e| e.kind == "recovery"));
    // Trying again while unreachable changes nothing and sends nothing.
    engine.reconcile_pending();
    assert_eq!(engine.get(&t.spec.id).unwrap(), t);
    assert!(matches!(
        engine.recover(&t.spec.id, t.version, Recovery::Retry),
        Err(TaskError::InvalidState(_))
    ));
    assert!(matches!(
        engine.cancel(&t.spec.id, t.version),
        Err(TaskError::InvalidState(_))
    ));
    // Reachable again: the turn still runs, so it is followed and the
    // user can cancel it.
    *host.gone.lock().unwrap() = false;
    engine.reconcile_pending();
    let t = engine.get(&t.spec.id).unwrap();
    assert!(matches!(t.state, TaskState::Running { .. }), "{t:?}");
    let t = engine.cancel(&t.spec.id, t.version).unwrap();
    let t = wait_for(&engine, &t.spec.id, "the interrupt", |t| {
        settled(t) && !matches!(t.state, TaskState::Cancelling { .. })
    });
    assert_eq!(t.state, TaskState::Cancelled { confirmed: true });
    assert_eq!(fake.user_messages().len(), 1);
    engine.shutdown();
}

#[test]
fn an_unreachable_recovering_task_can_be_abandoned() {
    let (fake, host) = Fake::start(
        "task-abandon",
        json!([[{"$tool": "Read"}, {"$wait_interrupt": true}]]),
    );
    let engine = Engine::open(fake.store(), host.clone()).unwrap();
    let t = engine.create("p", None, "the goal", limits()).unwrap();
    engine.start(&t.spec.id, t.version).unwrap();
    wait_for(&engine, &t.spec.id, "the turn", |t| {
        t.events.iter().any(|e| e.detail == "Read")
    });
    engine.shutdown();
    *host.gone.lock().unwrap() = true;
    let engine = Engine::open(fake.store(), host.clone()).unwrap();
    let t = engine.get(&t.spec.id).unwrap();
    let t = engine
        .recover(&t.spec.id, t.version, Recovery::Abandon)
        .unwrap();
    assert!(matches!(t.state, TaskState::Failed { .. }), "{t:?}");
    assert!(matches!(t.turns[0].outcome, Some(TurnOutcome::Lost { .. })));
    assert!(matches!(
        engine.recover(&t.spec.id, t.version, Recovery::Retry),
        Err(TaskError::InvalidState(_))
    ));
    assert_eq!(fake.user_messages().len(), 1);
    engine.shutdown();
}

#[test]
fn a_crash_between_the_state_and_the_intent_sends_nothing() {
    let (fake, host) = Fake::start("task-intent-fault", json!([[{"$text": "ok"}]]));
    let engine = Engine::open(fake.store(), host.clone()).unwrap();
    let t = engine.create("p", None, "job", limits()).unwrap();
    engine.inject_fault(Fault::Append {
        kind: "turn_intent".into(),
        mode: AppendFault::BeforeWrite,
    });
    assert!(matches!(
        engine.start(&t.spec.id, t.version),
        Err(TaskError::Halted(_))
    ));
    // Halted: nothing more is accepted, nothing was sent.
    assert!(engine.halted().is_some());
    assert!(matches!(
        engine.create("p", None, "more", limits()),
        Err(TaskError::Halted(_))
    ));
    std::thread::sleep(Duration::from_millis(300));
    assert!(fake.user_messages().is_empty());
    assert!(host
        .hub
        .lock()
        .unwrap()
        .sent
        .iter()
        .all(|op| !matches!(op, Op::Send { .. })));
    // Reopened, the task that never sent its turn is queued again.
    engine.shutdown();
    let engine = Engine::open(fake.store(), host).unwrap();
    let t = engine.get(&t.spec.id).unwrap();
    assert_eq!(t.state, TaskState::Queued);
    assert!(t.turns.is_empty());
    let t = engine.start(&t.spec.id, t.version).unwrap();
    let t = wait_for(&engine, &t.spec.id, "the answer", settled);
    assert!(matches!(t.state, TaskState::Done { .. }));
    assert_eq!(fake.user_messages().len(), 1);
    engine.shutdown();
}

#[test]
fn an_uncertain_journal_write_halts_until_reopened() {
    let (fake, host) = Fake::start("task-journal-fault", json!([[{"$text": "ok"}]]));
    let engine = Engine::open(fake.store(), host.clone()).unwrap();
    let t = engine.create("p", None, "job", limits()).unwrap();
    // The intent reaches the file but its sync fails: it may be there.
    engine.inject_fault(Fault::Append {
        kind: "turn_intent".into(),
        mode: AppendFault::AfterWrite,
    });
    assert!(matches!(
        engine.start(&t.spec.id, t.version),
        Err(TaskError::Halted(_))
    ));
    std::thread::sleep(Duration::from_millis(300));
    assert!(fake.user_messages().is_empty());
    engine.shutdown();
    // The intent is in the journal with no outcome: the restart asks the
    // session, which never took the turn, so the outcome is uncertain, not
    // sent again and not a success.
    let engine = Engine::open(fake.store(), host).unwrap();
    let t = engine.get(&t.spec.id).unwrap();
    assert!(matches!(t.state, TaskState::Uncertain { .. }), "{t:?}");
    std::thread::sleep(Duration::from_millis(300));
    assert!(fake.user_messages().is_empty());
    engine.shutdown();
}

#[test]
fn a_failed_snapshot_halts_and_the_journal_rebuilds_the_state() {
    let (fake, host) = Fake::start("task-snapshot-fault", json!([[{"$text": "ok"}]]));
    let engine = Engine::open(fake.store(), host.clone()).unwrap();
    let t = engine.create("p", None, "job", limits()).unwrap();
    engine.inject_fault(Fault::Snapshot("tasks".into()));
    let a = engine.create("p", None, "second", limits());
    assert!(matches!(a, Err(TaskError::Halted(_))));
    assert!(matches!(
        engine.start(&t.spec.id, t.version),
        Err(TaskError::Halted(_))
    ));
    assert!(fake.user_messages().is_empty());
    engine.shutdown();
    let engine = Engine::open(fake.store(), host).unwrap();
    // Both creations are in the journal, which is the truth.
    assert_eq!(engine.list().len(), 2);
    assert!(engine.halted().is_none());
    engine.shutdown();
}

// ---- delivery faults and manual turns, with a scripted stream ----

#[derive(Default)]
struct ScriptState {
    incoming: VecDeque<Recv>,
}

#[derive(Clone, Default)]
struct Script(Arc<Mutex<ScriptState>>);

impl Script {
    fn push(&self, r: Recv) {
        self.0.lock().unwrap().incoming.push_back(r);
    }
}

impl Transport for Script {
    fn send(&mut self, _op: &Op) -> Result<(), String> {
        Ok(())
    }
    fn recv(&mut self, timeout: Duration) -> Recv {
        let r = self.0.lock().unwrap().incoming.pop_front();
        match r {
            Some(r) => r,
            None => {
                std::thread::sleep(timeout);
                Recv::Timeout
            }
        }
    }
}

fn ev(epoch: &str, seq: u64, msg: Value) -> Recv {
    Recv::Event {
        epoch: epoch.into(),
        seq,
        msg,
    }
}

fn scripted(name: &str) -> (PathBuf, Script, TestHost) {
    let script = Script::default();
    script.push(ev(
        "e1",
        1,
        json!({"type":"control_response","response":{"subtype":"success","request_id":"deck-init","response":{"claude_code_version":"2.1.336"}}}),
    ));
    let host = host_over(Box::new(script.clone()));
    wait_idle(&host);
    (temp_dir(name).join("tasks"), script, host)
}

fn user_ops(host: &TestHost) -> usize {
    host.hub
        .lock()
        .unwrap()
        .sent
        .iter()
        .filter(|op| matches!(op, Op::Send { .. }))
        .count()
}

fn echo(text: &str) -> Value {
    json!({"type":"user","message":{"role":"user","content":text}})
}

#[test]
fn a_manual_turn_in_the_session_blocks_the_task() {
    let (dir, script, host) = scripted("task-manual");
    let engine = Engine::open(&dir, host.clone()).unwrap();
    let t = engine.create("p", None, "job", limits()).unwrap();
    script.push(ev("e1", 2, echo("typed by the user")));
    std::thread::sleep(Duration::from_millis(100));
    assert!(matches!(
        engine.start(&t.spec.id, t.version),
        Err(TaskError::Busy(_))
    ));
    assert_eq!(engine.get(&t.spec.id).unwrap().state, TaskState::Queued);
    assert_eq!(user_ops(&host), 0);
    // Once the manual turn ends the task may start.
    script.push(ev("e1", 3, json!({"type":"result","subtype":"success"})));
    std::thread::sleep(Duration::from_millis(100));
    let t = engine.start(&t.spec.id, t.version).unwrap();
    assert!(matches!(t.state, TaskState::Running { .. }));
    assert_eq!(user_ops(&host), 1);
    engine.shutdown();
}

#[test]
fn duplicate_and_replayed_events_end_the_turn_once() {
    let (dir, script, host) = scripted("task-dup");
    let engine = Engine::open(&dir, host.clone()).unwrap();
    let t = engine.create("p", None, "hello", limits()).unwrap();
    engine.start(&t.spec.id, t.version).unwrap();
    let result = json!({"type":"result","subtype":"success","result":"hi"});
    for r in [
        ev("e1", 2, echo("hello")),
        ev("e1", 2, echo("hello")),
        ev("e1", 1, json!({"type":"system","subtype":"init"})),
        ev("e1", 3, result.clone()),
        ev("e1", 3, result),
    ] {
        script.push(r);
    }
    let t = wait_for(&engine, &t.spec.id, "the answer", settled);
    assert!(matches!(&t.state, TaskState::Done { answer, .. } if answer == "hi"));
    assert_eq!(t.turns.len(), 1);
    std::thread::sleep(Duration::from_millis(200));
    let after = engine.get(&t.spec.id).unwrap();
    assert_eq!(after.version, t.version, "a duplicate changed the task");
    assert_eq!(user_ops(&host), 1);
    engine.shutdown();
}

#[test]
fn a_disconnect_mid_turn_is_uncertain_and_retry_is_explicit() {
    let (dir, script, host) = scripted("task-disconnect");
    let engine = Engine::open(&dir, host.clone()).unwrap();
    let t = engine.create("p", None, "hello", limits()).unwrap();
    engine.start(&t.spec.id, t.version).unwrap();
    script.push(ev("e1", 2, echo("hello")));
    // A new host process took over: the turn's outcome is lost.
    script.push(ev(
        "e2",
        1,
        json!({"type":"control_response","response":{"subtype":"success","request_id":"deck-init","response":{"claude_code_version":"2.1.336"}}}),
    ));
    let t = wait_for(&engine, &t.spec.id, "the loss", settled);
    assert!(matches!(t.state, TaskState::Uncertain { .. }), "{t:?}");
    std::thread::sleep(Duration::from_millis(200));
    assert_eq!(user_ops(&host), 1, "a lost turn was sent again");
    // The user chooses to send it again.
    let t = engine
        .recover(&t.spec.id, t.version, Recovery::Retry)
        .unwrap();
    assert!(matches!(t.state, TaskState::Running { .. }), "{t:?}");
    assert_eq!(user_ops(&host), 2);
    script.push(ev("e2", 2, echo("hello")));
    script.push(ev(
        "e2",
        3,
        json!({"type":"result","subtype":"success","result":"done"}),
    ));
    let t = wait_for(&engine, &t.spec.id, "the retry", settled);
    assert!(matches!(t.state, TaskState::Done { .. }), "{t:?}");
    engine.shutdown();
}

#[test]
fn transitions_follow_the_table() {
    let running = TaskState::Running { turn: "t".into() };
    let done = TaskState::Done {
        answer: "a".into(),
        review: Review::Unreviewed,
    };
    let accepted = TaskState::Done {
        answer: "a".into(),
        review: Review::Accepted,
    };
    assert!(allowed(&TaskState::Queued, &running));
    assert!(allowed(&running, &done));
    assert!(allowed(&done, &accepted));
    assert!(
        !allowed(&TaskState::Queued, &done),
        "an answer without a turn"
    );
    assert!(!allowed(&accepted, &running), "a final task ran again");
    assert!(
        !allowed(&TaskState::Uncertain { detail: "x".into() }, &done),
        "an unknown outcome became a success"
    );
    assert!(!allowed(
        &TaskState::Cancelled { confirmed: true },
        &TaskState::Recovering { turn: "t".into() }
    ));
    assert!(allowed(
        &running,
        &TaskState::Recovering { turn: "t".into() }
    ));
}

#[test]
fn another_operation_in_the_session_blocks_the_task_and_the_pane_is_released() {
    let (fake, host) = Fake::start("task-reserve", json!([[{"$text": "ok"}]]));
    let engine = Engine::open(fake.store(), host.clone()).unwrap();
    let t = engine.create("p", None, "job", limits()).unwrap();
    host.reserved
        .lock()
        .unwrap()
        .insert("p".into(), "an OR-01 turn".into());
    assert!(matches!(
        engine.start(&t.spec.id, t.version),
        Err(TaskError::Busy(_))
    ));
    std::thread::sleep(Duration::from_millis(200));
    assert!(fake.user_messages().is_empty());
    host.reserved.lock().unwrap().clear();
    let t = engine.start(&t.spec.id, t.version).unwrap();
    assert_eq!(host.reserved.lock().unwrap().get("p"), Some(&t.spec.id));
    wait_for(&engine, &t.spec.id, "the answer", settled);
    // Released once the turn ended.
    std::thread::sleep(Duration::from_millis(100));
    assert!(host.reserved.lock().unwrap().is_empty());
    engine.shutdown();
}

#[test]
fn a_turn_that_ended_while_the_orchestrator_was_down_is_recovered() {
    let (fake, host) = Fake::start(
        "task-ended-while-down",
        json!([[{"$tool": "Read"}, {"$sleep_ms": 800}, {"$text": "finished meanwhile"}]]),
    );
    let engine = Engine::open(fake.store(), host.clone()).unwrap();
    let t = engine.create("p", None, "the goal", limits()).unwrap();
    engine.start(&t.spec.id, t.version).unwrap();
    wait_for(&engine, &t.spec.id, "the turn", |t| {
        t.events.iter().any(|e| e.detail == "Read")
    });
    engine.shutdown();
    // The turn ends while nobody follows it; the stream's backlog is cut
    // back at its result.
    pump(&host, Duration::from_millis(2500));
    let engine = Engine::open(fake.store(), host).unwrap();
    let t = engine.get(&t.spec.id).unwrap();
    assert!(
        matches!(&t.state, TaskState::Done { answer, .. } if answer == "finished meanwhile"),
        "{t:?}"
    );
    assert_eq!(fake.user_messages().len(), 1);
    engine.shutdown();
}

#[test]
fn a_cancel_of_an_uncertain_task_is_not_confirmed() {
    let (dir, script, host) = scripted("task-cancel-uncertain");
    let engine = Engine::open(&dir, host).unwrap();
    let t = engine.create("p", None, "hello", limits()).unwrap();
    engine.start(&t.spec.id, t.version).unwrap();
    script.push(ev("e1", 2, echo("hello")));
    script.push(ev(
        "e2",
        1,
        json!({"type":"control_response","response":{"subtype":"success","request_id":"deck-init","response":{"claude_code_version":"2.1.336"}}}),
    ));
    let t = wait_for(&engine, &t.spec.id, "the loss", settled);
    assert!(matches!(t.state, TaskState::Uncertain { .. }), "{t:?}");
    let t = engine.cancel(&t.spec.id, t.version).unwrap();
    assert_eq!(t.state, TaskState::Cancelled { confirmed: false });
    engine.shutdown();
}

#[test]
fn a_send_the_session_refuses_returns_the_task_to_the_queue() {
    let (dir, script, host) = scripted("task-send-refused");
    let engine = Engine::open(&dir, host.clone()).unwrap();
    let t = engine.create("p", None, "hello", limits()).unwrap();
    // The link is down when the message goes out: nothing was sent.
    host.hub.lock().unwrap().closed = true;
    let t = engine.start(&t.spec.id, t.version).unwrap();
    assert_eq!(t.state, TaskState::Queued, "{t:?}");
    assert_eq!(user_ops(&host), 0);
    host.hub.lock().unwrap().closed = false;
    let t = engine.start(&t.spec.id, t.version).unwrap();
    assert!(matches!(t.state, TaskState::Running { .. }));
    assert_eq!(user_ops(&host), 1);
    let _ = script;
    engine.shutdown();
}
