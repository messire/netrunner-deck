//! The agent adapter against a deterministic fake agent process (and a
//! scripted transport for delivery faults). No account, network or money.

mod common;

use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::time::Duration;

use common::temp_dir;
use deck_agent::Op;
use deck_runtime::agent::billing::{self, BillingFacts, BillingMode, BillingState};
use deck_runtime::agent::pipe::{PipeConfig, PipeTransport};
use deck_runtime::agent::probe;
use deck_runtime::agent::*;
use serde_json::{json, Value};

pub fn fake_agent() -> PathBuf {
    let name = if cfg!(windows) {
        "fake_agent.exe"
    } else {
        "fake_agent"
    };
    // `<target>/<profile>/examples/`: the test binary sits in `deps/` below
    // the profile folder, deeper with cargo's separate build directory.
    let exe = std::env::current_exe().unwrap();
    exe.ancestors()
        .map(|dir| dir.join("examples").join(name))
        .find(|path| path.exists())
        .unwrap_or_else(|| panic!("build the example first (next to {})", exe.display()))
}

struct Fake {
    dir: PathBuf,
    log: PathBuf,
    scenario: PathBuf,
}

impl Fake {
    fn new(name: &str, scenario: Value) -> Fake {
        let dir = temp_dir(name);
        let scenario_path = dir.join("scenario.json");
        std::fs::write(&scenario_path, scenario.to_string()).unwrap();
        Fake {
            log: dir.join("agent.log"),
            scenario: scenario_path,
            dir,
        }
    }

    fn env(&self) -> Vec<(String, String)> {
        vec![
            (
                "FAKE_AGENT_SCENARIO".into(),
                self.scenario.display().to_string(),
            ),
            ("FAKE_AGENT_LOG".into(), self.log.display().to_string()),
        ]
    }

    fn session(&self, id: &str, resume: bool) -> ClaudeSession<PipeTransport> {
        let t = PipeTransport::start(
            PipeConfig {
                program: fake_agent(),
                cwd: self.dir.clone(),
                env: self.env(),
                env_remove: Vec::new(),
            },
            id,
            resume,
        )
        .unwrap();
        ClaudeSession::new(t)
    }

    fn log_lines(&self) -> Vec<String> {
        std::fs::read_to_string(&self.log)
            .unwrap_or_default()
            .lines()
            .map(str::to_string)
            .collect()
    }

    fn user_messages(&self) -> usize {
        self.log_lines()
            .iter()
            .filter(|l| l.starts_with("USER "))
            .count()
    }

    /// Billing from the fake's `auth status` and the session's stream.
    fn billing(&self, s: &ClaudeSession<PipeTransport>, confirm_credits_off: bool) -> BillingState {
        let input = probe::ProbeInput {
            program: fake_agent(),
            env: self.env(),
            home: self.dir.join("home"),
            project: self.dir.clone(),
            timeout: Duration::from_secs(20),
        };
        let mut facts: BillingFacts = probe::gather(&input, s.facts());
        // Only the fake's environment counts, not the test runner's.
        facts.env_conflicts = billing::env_conflicts(self.env());
        facts
            .settings_conflicts
            .retain(|c| !c.starts_with("managed"));
        if confirm_credits_off {
            facts.extra_usage_confirmed_for = facts.auth.as_ref().and_then(|a| a.identity.clone());
        }
        billing::classify(&facts)
    }
}

fn subscription_scenario(turns: Value) -> Value {
    json!({
        "auth_status": {"loggedIn": true, "authMethod": "claude.ai", "apiProvider": "firstParty",
                        "subscriptionType": "pro", "email": "user@example.com",
                        "loginExpiresAt": "2099-01-01T00:00:00.000Z"},
        "account": {"email": "user@example.com", "subscriptionType": "Claude Pro", "apiProvider": "firstParty"},
        "version": "2.1.336",
        "turns": turns,
    })
}

const WAIT: Duration = Duration::from_secs(20);

/// Events until `stop` matches one (included), or panics after a while.
fn until(s: &mut impl AgentSession, stop: impl Fn(&AgentEvent) -> bool) -> Vec<AgentEvent> {
    let mut seen = Vec::new();
    loop {
        let e = s
            .next_event(WAIT)
            .unwrap_or_else(|| panic!("no event in time; seen {seen:?}"));
        let done = stop(&e);
        seen.push(e);
        if done {
            return seen;
        }
    }
}

fn negotiated(s: &mut impl AgentSession) {
    until(s, |e| matches!(e, AgentEvent::Negotiated { .. }));
}

fn finished(events: &[AgentEvent]) -> &TurnOutcome {
    events
        .iter()
        .find_map(|e| match e {
            AgentEvent::TurnFinished { outcome, .. } => Some(outcome),
            _ => None,
        })
        .expect("a finished turn")
}

fn ready(fake: &Fake, s: &mut ClaudeSession<PipeTransport>) -> BillingState {
    negotiated(s);
    // The account arrives with the initialize answer; the session's
    // apiKeySource only with the first turn, so it is not required here.
    let b = fake.billing(s, true);
    assert_eq!(b.mode, BillingMode::Subscription, "{b:?}");
    b
}

#[test]
fn happy_path_turn_with_capabilities_and_usage() {
    let fake = Fake::new(
        "agent-happy",
        subscription_scenario(json!([[{"$tool": "Bash"}, {"$text": "all done"}]])),
    );
    let mut s = fake.session("11111111-1111-4111-8111-111111111111", false);
    assert_eq!(s.status(), SessionStatus::Starting);
    assert_eq!(
        s.capabilities().supports(Capability::StartTurn),
        Support::Unknown
    );
    let billing = ready(&fake, &mut s);
    assert_eq!(
        s.capabilities().supports(Capability::StartTurn),
        Support::Yes
    );
    assert_eq!(
        s.capabilities().supports(Capability::RemainingLimit),
        Support::Unknown
    );
    assert_eq!(s.status(), SessionStatus::Idle);

    s.start_turn("t1", "write the file", &billing).unwrap();
    let events = until(&mut s, |e| matches!(e, AgentEvent::TurnFinished { .. }));
    assert!(events.contains(&AgentEvent::TurnStarted { turn: "t1".into() }));
    assert!(events.iter().any(|e| matches!(e, AgentEvent::Progress { kind, detail, .. } if kind == "tool" && detail == "Bash")));
    assert_eq!(
        finished(&events),
        &TurnOutcome::Completed {
            text: "all done".into()
        }
    );
    let usage = events
        .iter()
        .find_map(|e| match e {
            AgentEvent::TurnFinished { usage, .. } => Some(usage.clone()),
            _ => None,
        })
        .unwrap();
    assert_eq!(usage.input_tokens, deck_runtime::Measure::Exact(10));
    assert_eq!(
        s.session_id().as_deref(),
        Some("11111111-1111-4111-8111-111111111111")
    );
    assert_eq!(s.status(), SessionStatus::Idle);
    // After the first turn the session also reported apiKeySource "none".
    assert_eq!(fake.billing(&s, true).mode, BillingMode::Subscription);
    assert_eq!(fake.user_messages(), 1);
}

#[test]
fn nothing_is_sent_unless_billing_allows_it() {
    let fake = Fake::new("agent-blocked", subscription_scenario(json!([])));
    let mut s = fake.session("22222222-2222-4222-8222-222222222222", false);
    negotiated(&mut s);
    let unconfirmed = fake.billing(&s, false);
    assert_eq!(unconfirmed.mode, BillingMode::Unknown);
    assert!(matches!(
        s.start_turn("t1", "go", &unconfirmed),
        Err(AdapterError::BillingBlocked(_))
    ));
    std::thread::sleep(Duration::from_millis(200));
    assert_eq!(fake.user_messages(), 0);
}

#[test]
fn paid_or_conflicting_configuration_is_refused() {
    // The session itself reports an API key.
    let mut scenario = subscription_scenario(json!([]));
    scenario["auth_status"]["authMethod"] = json!("api_key");
    scenario["account"] = json!({"apiKeySource": "ANTHROPIC_API_KEY"});
    let fake = Fake::new("agent-paid", scenario);
    let mut s = fake.session("33333333-3333-4333-8333-333333333333", false);
    negotiated(&mut s);
    let b = fake.billing(&s, true);
    assert_eq!(b.mode, BillingMode::Refused, "{b:?}");
    assert!(b.reasons.iter().any(|r| r.contains("api_key")));

    // A project settings file switches to an API key helper.
    let fake = Fake::new("agent-settings", subscription_scenario(json!([])));
    std::fs::create_dir_all(fake.dir.join(".git")).unwrap();
    std::fs::create_dir_all(fake.dir.join(".claude")).unwrap();
    std::fs::write(
        fake.dir.join(".claude").join("settings.json"),
        r#"{"apiKeyHelper":"./key.sh"}"#,
    )
    .unwrap();
    let mut s = fake.session("33333333-3333-4333-8333-333333333334", false);
    negotiated(&mut s);
    let b = fake.billing(&s, true);
    assert_eq!(b.mode, BillingMode::Refused);
    assert!(s.start_turn("t", "x", &b).is_err());
}

#[test]
fn expired_login_and_unsupported_version_block() {
    // Signed in, but the login's expiry is past.
    let mut scenario = subscription_scenario(json!([]));
    scenario["auth_status"]["loginExpiresAt"] = json!("2001-01-01T00:00:00.000Z");
    let fake = Fake::new("agent-expired", scenario);
    let mut s = fake.session("44444444-4444-4444-8444-444444444444", false);
    negotiated(&mut s);
    let b = fake.billing(&s, true);
    assert_eq!(b.mode, BillingMode::Refused);
    assert!(b.reasons.iter().any(|r| r.contains("expired")), "{b:?}");

    // Signed out.
    let mut scenario = subscription_scenario(json!([]));
    scenario["auth_status"] = json!({"loggedIn": false, "authMethod": "none"});
    scenario["auth_exit"] = json!(1);
    let fake = Fake::new("agent-signed-out", scenario);
    let mut s = fake.session("44444444-4444-4444-8444-444444444446", false);
    negotiated(&mut s);
    assert_eq!(fake.billing(&s, true).mode, BillingMode::Refused);

    let mut scenario = subscription_scenario(json!([]));
    scenario["version"] = json!("1.0.0");
    let fake = Fake::new("agent-old", scenario);
    let mut s = fake.session("44444444-4444-4444-8444-444444444445", false);
    negotiated(&mut s);
    assert_eq!(
        s.capabilities().supports(Capability::StartTurn),
        Support::No
    );
    assert_eq!(fake.billing(&s, true).mode, BillingMode::Refused);
    let fine = BillingState {
        mode: BillingMode::Subscription,
        reasons: vec![],
        plan: None,
        identity: None,
        extra_usage: billing::ExtraUsage::Off,
        resets_at_ms: None,
        agent_version: None,
    };
    assert_eq!(
        s.start_turn("t", "x", &fine),
        Err(AdapterError::Unsupported(Capability::StartTurn))
    );
}

#[test]
fn one_turn_at_a_time_and_cancel() {
    let fake = Fake::new(
        "agent-cancel",
        subscription_scenario(json!([[{"$text": "working"}, {"$wait_interrupt": true}]])),
    );
    let mut s = fake.session("55555555-5555-4555-8555-555555555555", false);
    let billing = ready(&fake, &mut s);
    s.start_turn("t1", "long job", &billing).unwrap();
    until(&mut s, |e| matches!(e, AgentEvent::TurnStarted { .. }));
    assert!(matches!(
        s.start_turn("t2", "another", &billing),
        Err(AdapterError::Busy(_))
    ));
    s.cancel().unwrap();
    let events = until(&mut s, |e| matches!(e, AgentEvent::TurnFinished { .. }));
    assert_eq!(finished(&events), &TurnOutcome::Interrupted);
    assert_eq!(fake.user_messages(), 1);
    assert!(fake.log_lines().iter().any(|l| l.contains("\"interrupt\"")));
    assert!(matches!(s.cancel(), Err(AdapterError::Invalid(_))));
}

#[test]
fn resume_continues_the_conversation_without_resending() {
    let fake = Fake::new(
        "agent-resume",
        subscription_scenario(json!([[{"$text": "first"}], [{"$text": "second"}]])),
    );
    let id = "66666666-6666-4666-8666-666666666666";
    let mut s = fake.session(id, false);
    let billing = ready(&fake, &mut s);
    s.start_turn("t1", "one", &billing).unwrap();
    until(&mut s, |e| matches!(e, AgentEvent::TurnFinished { .. }));

    s.resume(id).unwrap();
    let events = until(&mut s, |e| matches!(e, AgentEvent::Negotiated { .. }));
    assert!(events
        .iter()
        .any(|e| matches!(e, AgentEvent::ProcessExited { .. })));
    // Billing is checked again after the restart, before the next turn.
    let billing = fake.billing(&s, true);
    assert_eq!(billing.mode, BillingMode::Subscription);
    s.start_turn("t2", "two", &billing).unwrap();
    let events = until(&mut s, |e| matches!(e, AgentEvent::TurnFinished { .. }));
    assert_eq!(
        finished(&events),
        &TurnOutcome::Completed {
            text: "second".into()
        }
    );
    let args: Vec<String> = fake
        .log_lines()
        .into_iter()
        .filter(|l| l.starts_with("ARGS "))
        .collect();
    assert_eq!(args.len(), 2);
    assert!(args[0].contains(&format!("--session-id {id}")));
    assert!(args[1].contains(&format!("--resume {id}")));
    // Each message reached the agent exactly once.
    assert_eq!(fake.user_messages(), 2);
    let ins: Vec<_> = fake
        .log_lines()
        .into_iter()
        .filter(|l| l.contains("\"type\":\"user\""))
        .collect();
    assert_eq!(ins.len(), 2, "{ins:?}");
}

#[test]
fn a_crash_mid_turn_loses_the_turn_and_never_resends_it() {
    let fake = Fake::new(
        "agent-crash",
        subscription_scenario(json!([[{"$text": "half"}, {"$exit": 3}]])),
    );
    let mut s = fake.session("77777777-7777-4777-8777-777777777777", false);
    let billing = ready(&fake, &mut s);
    s.start_turn("t1", "risky", &billing).unwrap();
    let events = until(&mut s, |e| matches!(e, AgentEvent::TurnFinished { .. }));
    assert!(matches!(finished(&events), TurnOutcome::Lost { .. }));
    assert_eq!(s.status(), SessionStatus::Exited);
    assert!(matches!(
        s.start_turn("t2", "again", &billing),
        Err(AdapterError::Unsupported(_)) | Err(AdapterError::Busy(_))
    ));
    std::thread::sleep(Duration::from_millis(200));
    assert_eq!(fake.user_messages(), 1);
}

#[test]
fn permission_requests_are_answered_with_the_tool_input_unchanged() {
    let fake = Fake::new(
        "agent-perm",
        subscription_scenario(
            json!([[{"$ask": "Write", "$input": {"file_path": "a.txt", "content": "x"}}, {"$text": "wrote it"}]]),
        ),
    );
    let mut s = fake.session("88888888-8888-4888-8888-888888888888", false);
    let billing = ready(&fake, &mut s);
    s.start_turn("t1", "write a.txt", &billing).unwrap();
    let events = until(&mut s, |e| {
        matches!(e, AgentEvent::PermissionRequested { .. })
    });
    let Some(AgentEvent::PermissionRequested {
        request_id,
        tool,
        turn,
    }) = events.last()
    else {
        unreachable!()
    };
    assert_eq!((tool.as_str(), turn.as_deref()), ("Write", Some("t1")));
    assert!(matches!(
        s.status(),
        SessionStatus::AwaitingPermission { .. }
    ));
    assert!(matches!(
        s.respond("nope", true, ""),
        Err(AdapterError::Invalid(_))
    ));
    s.respond(request_id, true, "").unwrap();
    let events = until(&mut s, |e| matches!(e, AgentEvent::TurnFinished { .. }));
    assert!(events
        .iter()
        .any(|e| matches!(e, AgentEvent::PermissionClosed { .. })));
    assert_eq!(
        finished(&events),
        &TurnOutcome::Completed {
            text: "wrote it".into()
        }
    );
    let answer = fake
        .log_lines()
        .into_iter()
        .find(|l| l.contains("control_response") && l.contains("perm-1"))
        .unwrap();
    assert!(answer.contains("\"file_path\":\"a.txt\""), "{answer}");
}

#[test]
fn limit_exhaustion_stops_the_turn_and_blocks_the_next() {
    let fake = Fake::new(
        "agent-limit",
        subscription_scenario(json!([[
            {"type":"rate_limit_event","rate_limit_info":{"status":"rejected","resetsAt":4_102_444_800u64}},
            {"type":"assistant","error":"rate_limit","message":{"role":"assistant","content":[{"type":"text","text":"You've hit your session limit"}]}},
            {"$result": {"subtype":"success","is_error":true,"api_error_status":429}}
        ]])),
    );
    let mut s = fake.session("99999999-9999-4999-8999-999999999999", false);
    let billing = ready(&fake, &mut s);
    s.start_turn("t1", "work", &billing).unwrap();
    let events = until(&mut s, |e| matches!(e, AgentEvent::TurnFinished { .. }));
    assert_eq!(finished(&events), &TurnOutcome::LimitReached);
    assert!(events
        .iter()
        .any(|e| matches!(e, AgentEvent::BillingSignal { .. })));
    let after = fake.billing(&s, true);
    assert_eq!(after.mode, BillingMode::LimitReached);
    assert_eq!(after.resets_at_ms, Some(4_102_444_800_000));
    assert!(matches!(
        s.start_turn("t2", "more", &after),
        Err(AdapterError::BillingBlocked(_))
    ));
    assert_eq!(fake.user_messages(), 1);
}

#[test]
fn a_request_for_extra_payment_is_refused() {
    let fake = Fake::new(
        "agent-credits",
        subscription_scenario(json!([[
            {"type":"rate_limit_event","rate_limit_info":{"status":"allowed_warning","utilization":0.95,"overageEnabled":true}},
            {"$text": "almost out"}
        ]])),
    );
    let mut s = fake.session("aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa", false);
    let billing = ready(&fake, &mut s);
    s.start_turn("t1", "work", &billing).unwrap();
    until(&mut s, |e| matches!(e, AgentEvent::TurnFinished { .. }));
    let after = fake.billing(&s, true);
    assert_eq!(after.mode, BillingMode::Refused);
    assert_eq!(after.extra_usage, billing::ExtraUsage::On);
    assert_eq!(
        s.capabilities().supports(Capability::RemainingLimit),
        Support::Yes
    );
}

// ---- delivery faults, with a scripted transport ----

#[derive(Default)]
struct Scripted {
    incoming: VecDeque<Recv>,
    sent: Vec<Op>,
}

impl Transport for Scripted {
    fn send(&mut self, op: &Op) -> Result<(), String> {
        self.sent.push(op.clone());
        Ok(())
    }
    fn recv(&mut self, _timeout: Duration) -> Recv {
        self.incoming.pop_front().unwrap_or(Recv::Timeout)
    }
}

fn ev(epoch: &str, seq: u64, msg: Value) -> Recv {
    Recv::Event {
        epoch: epoch.into(),
        seq,
        msg,
    }
}

fn init_response() -> Value {
    json!({"type":"control_response","response":{"subtype":"success","request_id":"deck-init","response":{"claude_code_version":"2.1.336"}}})
}

fn ok_billing() -> BillingState {
    BillingState {
        mode: BillingMode::Subscription,
        reasons: vec![],
        plan: Some("x".into()),
        identity: None,
        extra_usage: billing::ExtraUsage::Off,
        resets_at_ms: None,
        agent_version: None,
    }
}

fn drain(s: &mut ClaudeSession<Scripted>) -> Vec<AgentEvent> {
    let mut out = Vec::new();
    while let Some(e) = s.next_event(Duration::from_millis(1)) {
        out.push(e);
    }
    out
}

fn echo(text: &str) -> Value {
    json!({"type":"user","message":{"role":"user","content":text}})
}

#[test]
fn duplicate_and_replayed_events_count_once() {
    let mut s = ClaudeSession::new(Scripted::default());
    s.transport_mut()
        .incoming
        .extend([ev("e1", 1, init_response())]);
    drain(&mut s);
    s.start_turn("t1", "hello", &ok_billing()).unwrap();
    let result = json!({"type":"result","subtype":"success","result":"hi"});
    s.transport_mut().incoming.extend([
        ev("e1", 2, echo("hello")),
        ev("e1", 2, echo("hello")),
        // A reconnect replays older events.
        ev("e1", 1, init_response()),
        ev("e1", 3, result.clone()),
        ev("e1", 3, result),
    ]);
    let events = drain(&mut s);
    let started = events
        .iter()
        .filter(|e| matches!(e, AgentEvent::TurnStarted { .. }))
        .count();
    let finished = events
        .iter()
        .filter(|e| matches!(e, AgentEvent::TurnFinished { .. }))
        .count();
    let negotiated = events
        .iter()
        .filter(|e| matches!(e, AgentEvent::Negotiated { .. }))
        .count();
    assert_eq!((started, finished, negotiated), (1, 1, 0), "{events:?}");
    assert_eq!(s.transport_mut().sent.len(), 1);
}

#[test]
fn disconnect_or_a_new_host_mid_turn_loses_the_turn() {
    let mut s = ClaudeSession::new(Scripted::default());
    s.transport_mut()
        .incoming
        .extend([ev("e1", 1, init_response())]);
    drain(&mut s);
    s.start_turn("t1", "hello", &ok_billing()).unwrap();
    s.transport_mut()
        .incoming
        .extend([ev("e1", 2, echo("hello")), ev("e2", 1, init_response())]);
    let events = drain(&mut s);
    assert!(events
        .iter()
        .any(|e| matches!(e, AgentEvent::HostChanged { epoch } if epoch == "e2")));
    assert!(events.iter().any(|e| matches!(
        e,
        AgentEvent::TurnFinished {
            outcome: TurnOutcome::Lost { .. },
            ..
        }
    )));
    // The same seq numbers from the new epoch are not taken as duplicates.
    s.start_turn("t2", "again", &ok_billing()).unwrap();
    s.transport_mut()
        .incoming
        .extend([ev("e2", 2, echo("again")), Recv::Closed]);
    let events = drain(&mut s);
    assert!(events.contains(&AgentEvent::TurnStarted { turn: "t2".into() }));
    assert!(events.iter().any(|e| matches!(e, AgentEvent::TurnFinished { turn, outcome: TurnOutcome::Lost { .. }, .. } if turn == "t2")));
    assert_eq!(s.status(), SessionStatus::Exited);
    // Only the two messages were ever sent.
    assert_eq!(s.transport_mut().sent.len(), 2);
}

#[test]
fn a_manual_turn_blocks_orchestrated_ones_and_is_reported() {
    let mut s = ClaudeSession::new(Scripted::default());
    s.transport_mut().incoming.extend([
        ev("e1", 1, init_response()),
        ev("e1", 2, echo("typed by the user")),
    ]);
    let events = drain(&mut s);
    assert!(events.contains(&AgentEvent::ForeignTurn { finished: false }));
    assert!(matches!(
        s.start_turn("t1", "x", &ok_billing()),
        Err(AdapterError::Busy(_))
    ));
    s.transport_mut()
        .incoming
        .extend([ev("e1", 3, json!({"type":"result","subtype":"success"}))]);
    let events = drain(&mut s);
    assert!(events.contains(&AgentEvent::ForeignTurn { finished: true }));
    assert_eq!(s.status(), SessionStatus::Idle);
    // A message typed during our turn marks it.
    s.start_turn("t1", "ours", &ok_billing()).unwrap();
    s.transport_mut().incoming.extend([
        ev("e1", 4, echo("ours")),
        ev("e1", 5, echo("also typed")),
        ev(
            "e1",
            6,
            json!({"type":"result","subtype":"success","result":"r"}),
        ),
    ]);
    let events = drain(&mut s);
    assert!(events.iter().any(|e| matches!(
        e,
        AgentEvent::TurnFinished {
            foreign_input: true,
            ..
        }
    )));
}

#[test]
fn capabilities_are_unknown_until_negotiated() {
    let mut s = ClaudeSession::new(Scripted::default());
    assert!(s
        .capabilities()
        .table()
        .iter()
        .all(|(_, sup)| *sup == Support::Unknown));
    assert_eq!(
        s.start_turn("t", "x", &ok_billing()),
        Err(AdapterError::Unsupported(Capability::StartTurn))
    );
    assert!(s.transport_mut().sent.is_empty());
    let _ = Path::new(".");
}

// ---- the journaled runner (gate, follow, recovery) ----

use deck_runtime::agent::runner::{self, Command, StartError, TurnEntry, TurnJournal};
use std::sync::mpsc;
use std::sync::Mutex;
use std::time::Instant;

fn entries(j: &Mutex<TurnJournal>) -> Vec<TurnEntry> {
    j.lock()
        .unwrap()
        .records()
        .iter()
        .map(|r| r.entry.clone())
        .collect()
}

#[test]
fn runner_journals_the_turn_without_its_text() {
    let fake = Fake::new(
        "runner-happy",
        subscription_scenario(json!([[{"$text": "done"}]])),
    );
    let j = Mutex::new(TurnJournal::open(fake.dir.join("turns")).unwrap());
    let mut s = fake.session("b1b1b1b1-b1b1-4b1b-8b1b-b1b1b1b1b1b1", false);
    let billing = ready(&fake, &mut s);
    runner::start(&mut s, &j, "w1:p1", "t1", "secret plan text", &billing).unwrap();
    let (_tx, rx) = mpsc::channel();
    let out = runner::follow(
        &mut s,
        &j,
        "t1",
        Instant::now() + WAIT,
        Duration::from_secs(5),
        &rx,
    );
    assert_eq!(
        out,
        TurnOutcome::Completed {
            text: "done".into()
        }
    );
    let e = entries(&j);
    assert!(
        matches!(&e[0], TurnEntry::Started { turn, pane, text_chars: 16, identity: Some(id) } if turn == "t1" && pane == "w1:p1" && id.starts_with("acct-"))
    );
    assert!(matches!(
        &e[1],
        TurnEntry::Finished {
            outcome: TurnOutcome::Completed { .. },
            usage: Some(_),
            ..
        }
    ));
    let raw = std::fs::read_to_string(fake.dir.join("turns").join("journal.jsonl")).unwrap();
    assert!(
        !raw.contains("secret plan text"),
        "the text is never journaled"
    );
    assert!(
        !raw.contains("user@example.com"),
        "no address in the journal"
    );
    assert_eq!(fake.user_messages(), 1);
}

#[test]
fn runner_refuses_unconfirmed_billing_and_sends_nothing() {
    let fake = Fake::new("runner-refused", subscription_scenario(json!([])));
    let j = Mutex::new(TurnJournal::open(fake.dir.join("turns")).unwrap());
    let mut s = fake.session("b2b2b2b2-b2b2-4b2b-8b2b-b2b2b2b2b2b2", false);
    negotiated(&mut s);
    let unknown = fake.billing(&s, false);
    let err = runner::start(&mut s, &j, "w1:p1", "t1", "go", &unknown).unwrap_err();
    assert!(matches!(
        err,
        StartError::Refused(AdapterError::BillingBlocked(_))
    ));
    assert!(
        matches!(&entries(&j)[..], [TurnEntry::Refused { reasons, .. }] if !reasons.is_empty())
    );
    std::thread::sleep(Duration::from_millis(200));
    assert_eq!(fake.user_messages(), 0);
}

#[test]
fn runner_cancels_on_request_and_at_the_deadline() {
    let fake = Fake::new(
        "runner-cancel",
        subscription_scenario(json!([
            [{"$text": "working"}, {"$wait_interrupt": true}],
            [{"$text": "working"}, {"$wait_interrupt": true}]
        ])),
    );
    let j = Mutex::new(TurnJournal::open(fake.dir.join("turns")).unwrap());
    let mut s = fake.session("b3b3b3b3-b3b3-4b3b-8b3b-b3b3b3b3b3b3", false);
    let billing = ready(&fake, &mut s);

    runner::start(&mut s, &j, "p", "t1", "long", &billing).unwrap();
    let (tx, rx) = mpsc::channel();
    tx.send(Command::Cancel).unwrap();
    let out = runner::follow(
        &mut s,
        &j,
        "t1",
        Instant::now() + WAIT,
        Duration::from_secs(10),
        &rx,
    );
    assert_eq!(out, TurnOutcome::Interrupted);

    runner::start(&mut s, &j, "p", "t2", "long", &billing).unwrap();
    let (_tx, rx) = mpsc::channel();
    let out = runner::follow(
        &mut s,
        &j,
        "t2",
        Instant::now() + Duration::from_millis(300),
        Duration::from_secs(10),
        &rx,
    );
    assert_eq!(out, TurnOutcome::Interrupted);
    assert_eq!(fake.user_messages(), 2);
    let finished = entries(&j)
        .iter()
        .filter(|e| {
            matches!(
                e,
                TurnEntry::Finished {
                    outcome: TurnOutcome::Interrupted,
                    foreign_input: false,
                    ..
                }
            )
        })
        .count();
    assert_eq!(
        finished, 2,
        "the agent's interruption note is nobody's input"
    );
}

#[test]
fn runner_stops_a_turn_when_usage_credits_turn_on() {
    let fake = Fake::new(
        "runner-credits",
        subscription_scenario(json!([[
            {"$text": "working"},
            {"type":"rate_limit_event","rate_limit_info":{"status":"allowed_warning","utilization":0.97,"overageEnabled":true}},
            {"$wait_interrupt": true}
        ]])),
    );
    let j = Mutex::new(TurnJournal::open(fake.dir.join("turns")).unwrap());
    let mut s = fake.session("b4b4b4b4-b4b4-4b4b-8b4b-b4b4b4b4b4b4", false);
    let billing = ready(&fake, &mut s);
    runner::start(&mut s, &j, "p", "t1", "work", &billing).unwrap();
    let (_tx, rx) = mpsc::channel();
    let out = runner::follow(
        &mut s,
        &j,
        "t1",
        Instant::now() + WAIT,
        Duration::from_secs(10),
        &rx,
    );
    assert_eq!(
        out,
        TurnOutcome::Interrupted,
        "stopped, not continued on credits"
    );
    assert!(fake.log_lines().iter().any(|l| l.contains("\"interrupt\"")));
    assert_eq!(fake.billing(&s, true).mode, BillingMode::Refused);
}

#[test]
fn runner_records_lost_when_the_agent_ignores_the_interrupt() {
    let dir = temp_dir("runner-grace");
    let j = Mutex::new(TurnJournal::open(dir.join("turns")).unwrap());
    let mut s = ClaudeSession::new(Scripted::default());
    s.transport_mut()
        .incoming
        .extend([ev("e1", 1, init_response())]);
    drain(&mut s);
    runner::start(&mut s, &j, "p", "t1", "x", &ok_billing()).unwrap();
    let (tx, rx) = mpsc::channel();
    tx.send(Command::Cancel).unwrap();
    let out = runner::follow(
        &mut s,
        &j,
        "t1",
        Instant::now() + WAIT,
        Duration::from_millis(300),
        &rx,
    );
    assert!(matches!(out, TurnOutcome::Lost { .. }), "{out:?}");
    assert_eq!(
        s.transport_mut()
            .sent
            .iter()
            .filter(|o| matches!(o, Op::Interrupt))
            .count(),
        1,
        "interrupted once, never resent"
    );
}

#[test]
fn a_turn_left_open_by_a_stopped_orchestrator_is_closed_as_lost() {
    let dir = temp_dir("runner-recover");
    {
        let mut j = TurnJournal::open(dir.join("turns")).unwrap();
        j.append(TurnEntry::Started {
            turn: "t9".into(),
            pane: "p".into(),
            identity: None,
            text_chars: 1,
        })
        .unwrap();
        assert!(j.is_open("t9"));
    }
    let j = TurnJournal::open(dir.join("turns")).unwrap();
    assert!(!j.is_open("t9"));
    assert!(matches!(
        &j.records().last().unwrap().entry,
        TurnEntry::Finished { turn, outcome: TurnOutcome::Lost { detail }, .. } if turn == "t9" && detail == runner::LOST_ON_RESTART
    ));
    drop(j);
    // Opening again adds nothing more.
    let j = TurnJournal::open(dir.join("turns")).unwrap();
    assert_eq!(j.records().len(), 2);
}
