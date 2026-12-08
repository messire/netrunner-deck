//! Workflows (OR-05): profiles, the bounded loop of fixes, what counts as
//! an approval, and recovery from the journal.

mod common;

use std::collections::BTreeMap;

use common::temp_dir;
use deck_runtime::workflow::*;
use serde_json::json;

fn spec(id: &str, profile: Profile) -> WorkflowSpec {
    let mut panes = BTreeMap::from([(Role::Executor, "p-exec".to_string())]);
    if profile == Profile::Orchestrated {
        panes.insert(Role::Critic, "p-critic".into());
        panes.insert(Role::Judge, "p-judge".into());
    }
    WorkflowSpec {
        id: id.into(),
        goal: "write add() in calc.py".into(),
        rules: vec!["no new dependencies".into()],
        profile,
        panes,
        workspace: "/ws".into(),
        files: if profile == Profile::Minimal {
            vec![]
        } else {
            vec!["calc.py".into()]
        },
        checks: if profile == Profile::Minimal {
            vec![]
        } else {
            vec!["tests".into()]
        },
        budgets: Budgets {
            max_rounds: 3,
            role_turns: 2,
            max_duration_ms: 3_600_000,
        },
        identity: "acct-0000000000000000".into(),
        created_ms: deck_runtime::store::now_ms(),
    }
}

fn file(sha: &str) -> Vec<FileSeen> {
    vec![FileSeen {
        path: "calc.py".into(),
        sha256: Some(sha.repeat(64 / sha.len())),
        size: Some(10),
    }]
}

fn check(passed: bool) -> Vec<CheckRun> {
    vec![CheckRun {
        id: "tests".into(),
        passed,
        ended: if passed { "exit 0" } else { "exit 1" }.into(),
        tail: if passed { "" } else { "1 failed" }.into(),
    }]
}

struct W {
    wfs: Workflows,
    id: String,
    tasks: u32,
}

impl W {
    fn new(name: &str, profile: Profile) -> Self {
        let mut wfs = Workflows::open(temp_dir(name)).unwrap();
        wfs.create(spec("wf-1", profile)).unwrap();
        W {
            wfs,
            id: "wf-1".into(),
            tasks: 0,
        }
    }
    fn wf(&self) -> Workflow {
        self.wfs.get(&self.id).unwrap().clone()
    }
    /// The driver's start of the role the workflow asks for.
    fn start(&mut self, role: Role) -> (String, String) {
        let Action::StartRole { role: r, goal } = self.wf().next_action() else {
            panic!("expected a role start, at {:?}", self.wf().stage);
        };
        assert_eq!(r, role);
        let (key, made) = self.wfs.intent(&self.id, role).unwrap();
        assert_eq!(made, goal, "the intent records the goal the task gets");
        self.tasks += 1;
        let task = format!("task-{}", self.tasks);
        self.wfs
            .write(WorkflowEntry::RoleTask {
                workflow: self.id.clone(),
                key,
                role,
                task: task.clone(),
            })
            .unwrap();
        (task, goal)
    }
    fn ended(&mut self, task: &str, end: TaskEnd) {
        self.wfs
            .write(WorkflowEntry::TaskEnded {
                workflow: self.id.clone(),
                task: task.into(),
                end,
            })
            .unwrap();
    }
    fn executed(&mut self) -> String {
        let (t, goal) = self.start(Role::Executor);
        self.ended(&t, TaskEnd::Done { bytes: 18 });
        goal
    }
    fn checked(&mut self, files: Vec<FileSeen>, checks: Vec<CheckRun>) {
        assert_eq!(self.wf().next_action(), Action::RunChecks);
        self.wfs
            .write(WorkflowEntry::Checked {
                workflow: self.id.clone(),
                files,
                checks,
            })
            .unwrap();
    }
    fn critique(&mut self, answer: &str, text: &str) -> String {
        let (t, goal) = self.start(Role::Critic);
        let round = self.wf().rounds.last().unwrap().clone();
        let read = |_: &str| Some(text.to_string());
        let findings = parse_findings(answer, &round, &read);
        self.wfs
            .write(WorkflowEntry::Critiqued {
                workflow: self.id.clone(),
                task: t,
                findings,
            })
            .unwrap();
        goal
    }
    fn judge(&mut self, answer: &str, current: Option<String>) -> String {
        let (t, goal) = self.start(Role::Judge);
        let rev = self.revision();
        self.wfs
            .write(WorkflowEntry::Judged {
                workflow: self.id.clone(),
                task: t,
                verdict: parse_verdict(answer),
                current: current.unwrap_or(rev),
            })
            .unwrap();
        goal
    }
    fn revision(&self) -> String {
        self.wf().rounds.last().unwrap().revision.clone().unwrap()
    }
    fn outcome(&self) -> (Outcome, String) {
        match self.wf().stage {
            Stage::Finished { outcome, reason } => (outcome, reason),
            s => panic!("not finished: {s:?}"),
        }
    }
}

fn verdict(approve: bool, revision: &str, dismissed: serde_json::Value) -> String {
    json!({
        "verdict": if approve { "approve" } else { "reject" },
        "revision": revision,
        "reasons": if approve { vec![] } else { vec!["add() returns a string"] },
        "dismissed": dismissed,
    })
    .to_string()
}

#[test]
fn a_defect_is_found_rejected_fixed_and_approved() {
    let mut w = W::new("wf-happy", Profile::Orchestrated);
    w.executed();
    w.checked(file("a"), check(true));
    let bad = "def add(a, b):\n    return str(a + b)\n";
    let critic_goal = w.critique(
        r#"Here it is: ```json
{"findings": [{"claim": "add returns a string", "evidence": {"file": "calc.py", "quote": "return str(a + b)"}},
              {"claim": "style is off", "evidence": {}}]}
```"#,
        bad,
    );
    // The critic sees the files and checks, never the executor's words.
    assert!(critic_goal.contains("calc.py") && critic_goal.contains("tests: passed"));
    let f = w.wf().rounds[0].findings.clone().unwrap();
    assert!(f[0].proven && !f[1].proven, "{f:?}");
    let rev = w.revision();
    let judge_goal = w.judge(&verdict(false, &rev, json!([])), None);
    assert!(
        judge_goal.contains(&rev)
            && judge_goal.contains("f1 [proven]")
            && judge_goal.contains("f2 [unproven]")
    );
    // Round 2: the executor gets the proven finding and the judge's reason.
    let fix_goal = w.executed();
    assert!(fix_goal.contains("round 2") && fix_goal.contains("add returns a string"));
    assert!(fix_goal.contains("judge: add() returns a string"));
    assert!(
        !fix_goal.contains("style is off"),
        "unproven findings are not sent as fixes"
    );
    w.checked(file("b"), check(true));
    w.critique(r#"{"findings": []}"#, "def add(a, b):\n    return a + b\n");
    let rev = w.revision();
    w.judge(&verdict(true, &rev, json!([])), None);
    let (o, why) = w.outcome();
    assert_eq!(o, Outcome::Approved, "{why}");
    assert_eq!(w.wf().rounds.len(), 2);
    assert_eq!(w.tasks, 6, "three roles, two rounds");
}

#[test]
fn a_failing_check_goes_back_to_the_executor_without_critic_or_judge() {
    let mut w = W::new("wf-checks", Profile::Orchestrated);
    w.executed();
    w.checked(file("a"), check(false));
    let goal = w.executed();
    assert!(goal.contains("the check tests failed (exit 1): 1 failed"));
    assert_eq!(w.tasks, 2, "no critic or judge turn for a failed check");
    // A missing file is the same.
    w.checked(
        vec![FileSeen {
            path: "calc.py".into(),
            sha256: None,
            size: None,
        }],
        check(true),
    );
    let goal = w.executed();
    assert!(goal.contains("the file calc.py is missing"));
}

#[test]
fn an_approval_that_is_not_backed_is_not_an_approval() {
    // A verdict for another revision.
    let mut w = W::new("wf-stale-verdict", Profile::Orchestrated);
    w.executed();
    w.checked(file("a"), check(true));
    w.critique(r#"{"findings": []}"#, "");
    w.judge(&verdict(true, "000000000000", json!([])), None);
    let (o, why) = w.outcome();
    assert_eq!(o, Outcome::Blocked);
    assert!(why.contains("names revision 000000000000"), "{why}");

    // The files changed after the checks.
    let mut w = W::new("wf-changed", Profile::Orchestrated);
    w.executed();
    w.checked(file("a"), check(true));
    w.critique(r#"{"findings": []}"#, "");
    let rev = w.revision();
    w.judge(&verdict(true, &rev, json!([])), Some("ffffffffffff".into()));
    let (o, why) = w.outcome();
    assert_eq!(o, Outcome::Blocked);
    assert!(why.contains("changed after the checks"), "{why}");

    // An approval that leaves a proven finding open: another round.
    let mut w = W::new("wf-open-finding", Profile::Orchestrated);
    w.executed();
    w.checked(file("a"), check(true));
    w.critique(
        r#"{"findings": [{"claim": "bug", "evidence": {"file": "calc.py", "quote": "str("}}]}"#,
        "return str(a)",
    );
    let rev = w.revision();
    w.judge(&verdict(true, &rev, json!([])), None);
    assert_eq!(w.wf().rounds.len(), 2);
    assert!(w.wf().rounds[0]
        .outcome
        .as_deref()
        .unwrap()
        .contains("proven findings open: f1"));
    // Dismissed with a reason, it may be approved.
    w.executed();
    w.checked(file("b"), check(true));
    w.critique(
        r#"{"findings": [{"claim": "bug", "evidence": {"file": "calc.py", "quote": "str("}}]}"#,
        "return str(a)",
    );
    let rev = w.revision();
    w.judge(
        &verdict(
            true,
            &rev,
            json!([{"finding": "f1", "reason": "str() is required by the goal"}]),
        ),
        None,
    );
    assert_eq!(w.outcome().0, Outcome::Approved);

    // A role answer without the structured part blocks: no default.
    let mut w = W::new("wf-no-json", Profile::Orchestrated);
    w.executed();
    w.checked(file("a"), check(true));
    w.critique("Looks good to me!", "");
    let (o, why) = w.outcome();
    assert_eq!(o, Outcome::Blocked);
    assert!(why.contains("no JSON"), "{why}");
    let mut w = W::new("wf-no-verdict", Profile::Orchestrated);
    w.executed();
    w.checked(file("a"), check(true));
    w.critique(r#"{"findings": []}"#, "");
    w.judge(r#"{"verdict": "probably fine"}"#, None);
    assert_eq!(w.outcome().0, Outcome::Blocked);
}

#[test]
fn evidence_is_checked_by_deck() {
    let round = Round {
        n: 1,
        files: file("a"),
        revision: Some("r".into()),
        checks: check(false),
        ..Round::default()
    };
    let read = |p: &str| (p == "calc.py").then(|| "def add(a, b): return a - b".to_string());
    let f = parse_findings(
        &json!({"findings": [
            {"claim": "tests fail", "evidence": {"check": "tests"}},
            {"claim": "lint fails", "evidence": {"check": "lint"}},
            {"claim": "subtracts", "evidence": {"file": "calc.py", "quote": "a - b"}},
            {"claim": "invented", "evidence": {"file": "calc.py", "quote": "a * b"}},
            {"claim": "elsewhere", "evidence": {"file": "other.py", "quote": "x"}},
            {"claim": "trust me"}
        ]})
        .to_string(),
        &round,
        &read,
    )
    .unwrap();
    let proven: Vec<bool> = f.iter().map(|f| f.proven).collect();
    assert_eq!(proven, [true, false, true, false, false, false], "{f:?}");
    assert!(parse_findings(r#"{"findings": [{"evidence": {}}]}"#, &round, &read).is_err());
}

#[test]
fn the_loop_is_bounded() {
    // Out of rounds: partial, not approved.
    let mut w = W::new("wf-budget", Profile::Orchestrated);
    for (i, sha) in ["a", "b", "c"].into_iter().enumerate() {
        w.executed();
        w.checked(file(sha), check(i == 2));
    }
    w.critique(r#"{"findings": []}"#, "");
    let rev = w.revision();
    w.judge(&verdict(false, &rev, json!([])), None);
    let (o, why) = w.outcome();
    assert_eq!(o, Outcome::Partial);
    assert!(why.contains("3 of 3 rounds"), "{why}");

    // No progress: the same files twice.
    let mut w = W::new("wf-stuck", Profile::Orchestrated);
    w.executed();
    w.checked(file("a"), check(false));
    w.executed();
    w.checked(file("a"), check(false));
    let (o, why) = w.outcome();
    assert_eq!(o, Outcome::Blocked);
    assert!(why.contains("no progress"), "{why}");
}

#[test]
fn a_role_waiting_for_the_subscription_holds_the_workflow() {
    let mut w = W::new("wf-limit", Profile::Orchestrated);
    let (t, _) = w.start(Role::Executor);
    w.ended(
        &t,
        TaskEnd::Waiting {
            reasons: vec!["the subscription's usage limit is reached".into()],
        },
    );
    assert!(matches!(w.wf().stage, Stage::Waiting { .. }));
    assert_eq!(w.wf().next_action(), Action::Wait, "nothing else starts");
    w.wfs
        .write(WorkflowEntry::Resumed {
            workflow: w.id.clone(),
        })
        .unwrap();
    assert!(matches!(w.wf().stage, Stage::Role { task: Some(_), .. }));
    w.ended(&t, TaskEnd::Done { bytes: 2 });
    assert_eq!(w.wf().next_action(), Action::RunChecks);
}

#[test]
fn unknown_failed_and_cancelled_roles_end_the_workflow_without_a_retry() {
    for (end, outcome) in [
        (
            TaskEnd::Uncertain {
                detail: "restart".into(),
            },
            Outcome::Blocked,
        ),
        (
            TaskEnd::Failed {
                reason: "turn limit".into(),
            },
            Outcome::Failed,
        ),
        (TaskEnd::Cancelled, Outcome::Cancelled),
    ] {
        let mut w = W::new("wf-end", Profile::Orchestrated);
        let (t, _) = w.start(Role::Executor);
        w.ended(&t, end);
        assert_eq!(w.outcome().0, outcome);
        assert_eq!(w.wf().next_action(), Action::Done);
    }
}

#[test]
fn repeated_and_late_events_change_nothing() {
    let mut w = W::new("wf-dup", Profile::Orchestrated);
    let (t, _) = w.start(Role::Executor);
    w.ended(&t, TaskEnd::Done { bytes: 2 });
    let v = w.wf().version;
    w.ended(&t, TaskEnd::Done { bytes: 2 });
    w.ended("task-other", TaskEnd::Failed { reason: "x".into() });
    w.wfs
        .write(WorkflowEntry::Critiqued {
            workflow: w.id.clone(),
            task: t.clone(),
            findings: Ok(vec![]),
        })
        .unwrap();
    assert_eq!(w.wf().version, v);
    assert_eq!(w.wf().stage, Stage::Checking);
    // After a cancel, a check result that comes late is ignored.
    let v = w.wf().version;
    w.wfs.cancel(&w.id, v).unwrap();
    w.checked_late();
    assert_eq!(w.outcome().0, Outcome::Cancelled);
}

impl W {
    fn checked_late(&mut self) {
        self.wfs
            .write(WorkflowEntry::Checked {
                workflow: self.id.clone(),
                files: file("a"),
                checks: check(true),
            })
            .unwrap();
    }
}

#[test]
fn the_journal_brings_a_workflow_back_as_it_was() {
    let dir = temp_dir("wf-reopen");
    {
        let mut wfs = Workflows::open(&dir).unwrap();
        wfs.create(spec("wf-1", Profile::Orchestrated)).unwrap();
        // The intent is written, the task never was: a restart here.
        wfs.intent("wf-1", Role::Executor).unwrap();
    }
    let mut wfs = Workflows::open(&dir).unwrap();
    let open = wfs.open_intents();
    assert_eq!(open.len(), 1);
    assert!(open[0].2.contains("You are the executor"));
    assert!(matches!(
        wfs.get("wf-1").unwrap().stage,
        Stage::Role {
            role: Role::Executor,
            task: None
        }
    ));
    wfs.write(WorkflowEntry::RoleRetried {
        workflow: "wf-1".into(),
        key: open[0].1.clone(),
    })
    .unwrap();
    assert!(wfs.open_intents().is_empty());
    let before = wfs.get("wf-1").unwrap().clone();
    drop(wfs);
    assert_eq!(Workflows::open(&dir).unwrap().get("wf-1").unwrap(), &before);
}

#[test]
fn simple_profiles_stay_simple() {
    // Minimal: one task, its answer, nothing else.
    let mut w = W::new("wf-minimal", Profile::Minimal);
    let goal = w.executed();
    assert!(!goal.contains("critic") && !goal.contains("judge"));
    assert_eq!(w.outcome().0, Outcome::Answered);
    assert_eq!(w.tasks, 1);
    // Managed: the task, then the checks decide.
    let mut w = W::new("wf-managed", Profile::Managed);
    w.executed();
    w.checked(file("a"), check(false));
    w.executed();
    w.checked(file("b"), check(true));
    assert_eq!(w.outcome().0, Outcome::Approved);
    assert_eq!(w.tasks, 2);
}

#[test]
fn a_spec_is_checked() {
    let ok = spec("wf-x", Profile::Orchestrated);
    assert!(validate(&ok).is_ok());
    let mut same = ok.clone();
    same.panes.insert(Role::Judge, "p-critic".into());
    assert!(validate(&same).is_err(), "each role its own session");
    let mut out = ok.clone();
    out.files = vec!["../etc/passwd".into()];
    assert!(validate(&out).is_err());
    let mut rounds = ok.clone();
    rounds.budgets.max_rounds = 0;
    assert!(validate(&rounds).is_err());
    let mut secret = ok.clone();
    secret
        .rules
        .push(format!("use key sk-ant-api03-{}", "a1".repeat(30)));
    assert!(validate(&secret).is_err());
    let mut managed = spec("wf-m", Profile::Managed);
    managed.checks.clear();
    assert!(validate(&managed).is_err(), "managed needs a check");
    // The goal and rules change only by the user's revision, and only
    // for role tasks to come.
    let mut wfs = Workflows::open(temp_dir("wf-revise")).unwrap();
    wfs.create(ok).unwrap();
    let v = wfs.get("wf-x").unwrap().version;
    assert!(matches!(
        wfs.revise("wf-x", v + 1, Some("other".into()), None),
        Err(WorkflowError::Conflict { .. })
    ));
    let w = wfs
        .revise("wf-x", v, Some("write sub() too".into()), None)
        .unwrap();
    assert!(w.role_goal(Role::Executor).contains("write sub() too"));
}

#[test]
fn hostile_answers_are_refused_not_panicked_on() {
    let round = Round {
        n: 1,
        files: file("a"),
        revision: Some("r".into()),
        checks: check(true),
        ..Round::default()
    };
    let read = |_: &str| Some(String::new());
    for answer in [
        "} {",
        "Done } see {",
        "}{",
        "{",
        "}",
        "",
        "```json\n}\n```",
        "{\"findings\": 3}",
    ] {
        assert!(parse_findings(answer, &round, &read).is_err(), "{answer:?}");
        assert!(parse_verdict(answer).is_err(), "{answer:?}");
    }
}

#[test]
fn a_round_that_changes_nothing_is_not_judged_again() {
    // Round 1: a proven finding, rejected. Round 2 leaves the files as
    // they were: a new critic that finds nothing must not lead to an
    // approval of the same revision.
    let mut w = W::new("wf-same", Profile::Orchestrated);
    w.executed();
    w.checked(file("a"), check(true));
    w.critique(
        r#"{"findings": [{"claim": "returns a string", "evidence": {"file": "calc.py", "quote": "str("}}]}"#,
        "return str(a + b)",
    );
    let rev = w.revision();
    w.judge(&verdict(false, &rev, json!([])), None);
    w.executed();
    w.checked(file("a"), check(true));
    let (o, why) = w.outcome();
    assert_eq!(o, Outcome::Blocked);
    assert!(why.contains("no progress"), "{why}");
    assert!(w.wf().rounds[1].critic.is_none());
}

#[test]
fn a_managed_workflow_without_listed_files_uses_its_rounds() {
    let mut s = spec("wf-1", Profile::Managed);
    s.files.clear();
    let mut w = W {
        wfs: Workflows::open(temp_dir("wf-nofiles")).unwrap(),
        id: "wf-1".into(),
        tasks: 0,
    };
    w.wfs.create(s).unwrap();
    for _ in 0..2 {
        w.executed();
        w.checked(vec![], check(false));
    }
    assert_eq!(w.wf().rounds.len(), 3, "{:?}", w.wf().stage);
    w.executed();
    w.checked(vec![], check(true));
    assert_eq!(w.outcome().0, Outcome::Approved);
}

#[test]
fn the_time_budget_holds_at_every_step() {
    let late = |name: &str, profile| {
        let mut s = spec("wf-1", profile);
        s.created_ms = deck_runtime::store::now_ms() - 2 * 3_600_000;
        s.budgets.max_duration_ms = 3_600_000;
        let mut w = W {
            wfs: Workflows::open(temp_dir(name)).unwrap(),
            id: "wf-1".into(),
            tasks: 0,
        };
        w.wfs.create(s).unwrap();
        w
    };
    // Passing checks after the deadline: partial, not approved.
    let mut w = late("wf-late-managed", Profile::Managed);
    w.executed();
    w.checked(file("a"), check(true));
    assert_eq!(w.outcome().0, Outcome::Partial);
    // Orchestrated: checks passed after the deadline start no critic.
    let mut w = late("wf-late-judge", Profile::Orchestrated);
    w.executed();
    w.wfs
        .write(WorkflowEntry::Checked {
            workflow: w.id.clone(),
            files: file("a"),
            checks: check(true),
        })
        .unwrap();
    assert_eq!(w.outcome().0, Outcome::Partial);
    // The driver's expiry while a role works.
    let mut w = W::new("wf-expired", Profile::Orchestrated);
    w.start(Role::Executor);
    w.wfs
        .write(WorkflowEntry::Expired {
            workflow: w.id.clone(),
        })
        .unwrap();
    let (o, why) = w.outcome();
    assert_eq!(o, Outcome::Partial);
    assert!(why.contains("time budget"));
}
