//! Deck's tools for the agent: catalog, policy, decisions, call log,
//! execution and the MCP server (OR-04).

mod common;

use std::time::Instant;

use common::temp_dir;
use deck_runtime::artifact;
use deck_runtime::context::{Change, Contexts, Edit, Source, TaskContext};
use deck_runtime::store::{AppendFault, Fault};
use deck_runtime::tools::*;
use deck_runtime::CancelToken;
use serde_json::{json, Value};

/// A program and arguments, without a shell, for this platform.
fn program(unix: &[&str], windows: &[&str]) -> (String, Vec<String>) {
    let v = if cfg!(windows) { windows } else { unix };
    (
        v[0].to_string(),
        v[1..].iter().map(|s| s.to_string()).collect(),
    )
}

fn check(id: &str, unix: &[&str], windows: &[&str]) -> Check {
    let (program, args) = program(unix, windows);
    Check {
        id: id.into(),
        program,
        args,
        cwd: String::new(),
        timeout_ms: 30_000,
        max_output_bytes: 4096,
        isolation: Isolation::None,
    }
}

fn exit_with(code: &str) -> Check {
    check(
        &format!("exit-{code}"),
        &["sh", "-c", &format!("echo out; exit {code}")],
        &["cmd", "/C", &format!("echo out& exit {code}")],
    )
}

fn call(task: &str, tool: &str, input: Value) -> Call {
    Call {
        task: task.into(),
        tool: tool.into(),
        input,
    }
}

/// A task context with a workspace holding one linked file.
fn task_context(name: &str) -> (TaskContext, std::path::PathBuf) {
    let ws = temp_dir(name).join("ws");
    std::fs::create_dir_all(ws.join("sub")).unwrap();
    std::fs::write(ws.join("report.md"), "# Report\nall good\n").unwrap();
    let root = ws.canonicalize().unwrap();
    let label = root.display().to_string();
    let mut cs = Contexts::open(temp_dir(&format!("{name}-ctx"))).unwrap();
    cs.create("task-1", "ship", Some(label)).unwrap();
    let a = artifact::register(&root, "task-1", "report.md", "user").unwrap();
    let c = cs
        .edit(
            "task-1",
            Edit {
                base: 1,
                source: Source::User,
                changes: vec![Change::LinkArtifact { artifact: a }],
            },
        )
        .unwrap()
        .clone();
    (c, ws)
}

#[test]
fn the_catalog_is_short_and_each_tool_has_a_schema() {
    let c = catalog();
    let names: Vec<&str> = c.iter().map(|d| d.name).collect();
    assert_eq!(
        names,
        [
            TOOL_ARTIFACTS,
            TOOL_ARTIFACT_READ,
            TOOL_CHECK,
            TOOL_MEMORY_SEARCH,
            TOOL_MEMORY_NOTE
        ]
    );
    for d in &c {
        assert!(d.purpose.len() < 160, "{}", d.name);
        assert_eq!(d.input_schema["type"], "object");
        assert_eq!(d.input_schema["additionalProperties"], false);
        assert!(!d.rights.is_empty());
    }
    // The whole catalog as the agent lists it stays small.
    let listed = serde_json::to_string(&c).unwrap();
    assert!(listed.len() < 2048, "{}", listed.len());
}

#[test]
fn calls_are_checked_against_the_tasks_grants() {
    let mut ps = PolicyStore::open(temp_dir("tools-decide")).unwrap();
    ps.set_check(exit_with("0")).unwrap();
    let mut sandboxed = exit_with("0");
    sandboxed.id = "sandboxed".into();
    sandboxed.isolation = Isolation::Required;
    ps.set_check(sandboxed).unwrap();
    ps.grant(
        "task-1",
        &[TOOL_ARTIFACTS.into(), TOOL_CHECK.into()],
        &["exit-0".into(), "sandboxed".into()],
        &[],
    )
    .unwrap();
    let p = ps.policy().clone();

    // Allowed.
    assert_eq!(
        decide(&p, &call("task-1", TOOL_ARTIFACTS, json!({}))),
        Ok(Plan::ListArtifacts)
    );
    assert!(matches!(
        decide(&p, &call("task-1", TOOL_CHECK, json!({"check_id": "exit-0"}))),
        Ok(Plan::RunCheck(c)) if c.id == "exit-0"
    ));
    // Unknown tool, a tool not granted, another task.
    assert_eq!(
        decide(&p, &call("task-1", "Bash", json!({}))),
        Err(Refusal::UnknownTool("Bash".into()))
    );
    assert!(matches!(
        decide(
            &p,
            &call("task-1", TOOL_ARTIFACT_READ, json!({"artifact_id": "a-1"}))
        ),
        Err(Refusal::NotGranted(_))
    ));
    assert!(matches!(
        decide(&p, &call("task-2", TOOL_ARTIFACTS, json!({}))),
        Err(Refusal::NotGranted(_))
    ));
    // Bad input: extra field, wrong type, missing, not an object.
    for input in [
        json!({"check_id": "exit-0", "args": ["--all"]}),
        json!({"check_id": 7}),
        json!({}),
        json!("exit-0"),
    ] {
        assert!(
            matches!(
                decide(&p, &call("task-1", TOOL_CHECK, input.clone())),
                Err(Refusal::BadInput(_))
            ),
            "{input}"
        );
    }
    assert!(matches!(
        decide(
            &p,
            &call("task-1", TOOL_ARTIFACTS, json!({"path": "../.."}))
        ),
        Err(Refusal::BadInput(_))
    ));
    // A check that is not granted, or needs isolation Deck does not have.
    ps.set_check(exit_with("1")).unwrap();
    let p = ps.policy().clone();
    assert!(matches!(
        decide(
            &p,
            &call("task-1", TOOL_CHECK, json!({"check_id": "exit-1"}))
        ),
        Err(Refusal::NotGranted(_))
    ));
    assert_eq!(
        decide(
            &p,
            &call("task-1", TOOL_CHECK, json!({"check_id": "sandboxed"}))
        ),
        Err(Refusal::IsolationUnavailable("sandboxed".into()))
    );
    // Changed after the grant: stale until granted again; removed: unknown.
    let mut changed = exit_with("0");
    changed.args.push("--more".into());
    ps.set_check(changed).unwrap();
    assert_eq!(
        decide(
            ps.policy(),
            &call("task-1", TOOL_CHECK, json!({"check_id": "exit-0"}))
        ),
        Err(Refusal::StaleGrant("exit-0".into()))
    );
    ps.remove_check("exit-0").unwrap();
    assert_eq!(
        decide(
            ps.policy(),
            &call("task-1", TOOL_CHECK, json!({"check_id": "exit-0"}))
        ),
        Err(Refusal::UnknownCheck("exit-0".into()))
    );
}

#[test]
fn the_policy_refuses_bad_checks_and_grants_and_survives_a_restart() {
    let dir = temp_dir("tools-policy");
    let mut ps = PolicyStore::open(&dir).unwrap();
    let bad = |f: &dyn Fn(&mut Check)| {
        let mut c = exit_with("0");
        f(&mut c);
        c
    };
    for c in [
        bad(&|c| c.cwd = "../outside".into()),
        // Refused on every platform, whichever it was written for.
        bad(&|c| c.cwd = r"C:\Windows".into()),
        bad(&|c| c.cwd = "/etc".into()),
        bad(&|c| c.cwd = r"sub\..\..".into()),
        bad(&|c| c.timeout_ms = MAX_CHECK_TIMEOUT_MS + 1),
        bad(&|c| c.max_output_bytes = MAX_CHECK_OUTPUT_BYTES + 1),
        bad(&|c| c.id = "has space".into()),
        bad(&|c| c.program = " ".into()),
        bad(&|c| c.args.push(format!("--token=sk-ant-{}", "x1".repeat(20)))),
    ] {
        assert!(
            matches!(ps.set_check(c.clone()), Err(PolicyError::Invalid(_))),
            "{c:?}"
        );
    }
    ps.set_check(exit_with("0")).unwrap();
    assert!(matches!(
        ps.grant("task-1", &["deck_shell".into()], &[], &[]),
        Err(PolicyError::Invalid(_))
    ));
    assert!(matches!(
        ps.grant("task-1", &[TOOL_ARTIFACTS.into()], &["exit-0".into()], &[]),
        Err(PolicyError::Invalid(_))
    ));
    assert!(matches!(
        ps.grant("task-1", &[TOOL_CHECK.into()], &["nope".into()], &[]),
        Err(PolicyError::Invalid(_))
    ));
    ps.grant("task-1", &[TOOL_CHECK.into()], &["exit-0".into()], &[])
        .unwrap();
    let before = ps.policy().clone();
    drop(ps);
    let ps = PolicyStore::open(&dir).unwrap();
    assert_eq!(ps.policy(), &before);
}

#[test]
fn a_refused_call_runs_nothing_and_a_start_that_is_not_written_does_not_run() {
    let dir = temp_dir("tools-log");
    let mut ps = PolicyStore::open(temp_dir("tools-log-policy")).unwrap();
    // A check that would leave a file behind if it ran.
    let (ctx, ws) = task_context("tools-log");
    let marker = ws.join("ran.txt");
    let mut c = check(
        "touch",
        &["sh", "-c", "echo x > ran.txt"],
        &["cmd", "/C", "echo x> ran.txt"],
    );
    c.cwd = String::new();
    ps.set_check(c).unwrap();
    let mut log = CallLog::open(&dir).unwrap();

    // Not granted: refused, journaled, nothing ran.
    let r = begin(
        ps.policy(),
        &mut log,
        &call("task-1", TOOL_CHECK, json!({"check_id": "touch"})),
    );
    assert!(matches!(r, Err(Refusal::NotGranted(_))));
    assert!(!marker.exists());
    assert_eq!(log.summary("task-1").refused, 1);

    // Granted, but the start cannot be journaled: refused, not run.
    ps.grant("task-1", &[TOOL_CHECK.into()], &["touch".into()], &[])
        .unwrap();
    log.inject_fault(Fault::Append {
        kind: "started".into(),
        mode: AppendFault::BeforeWrite,
    });
    let r = begin(
        ps.policy(),
        &mut log,
        &call("task-1", TOOL_CHECK, json!({"check_id": "touch"})),
    );
    assert!(r.is_err());
    assert!(!marker.exists());

    // Halted after the failed write: reopened, it runs and is journaled with its end.
    assert!(log.halted().is_some());
    drop(log);
    let mut log = CallLog::open(&dir).unwrap();
    let (id, plan) = begin(
        ps.policy(),
        &mut log,
        &call("task-1", TOOL_CHECK, json!({"check_id": "touch"})),
    )
    .unwrap();
    let out = execute(&plan, &ctx, &CancelToken::new());
    assert!(!out.is_error, "{:?}", out.result);
    finish(&mut log, &id, &out).unwrap();
    assert!(marker.exists());
    let s = log.summary("task-1");
    assert_eq!((s.started, s.done, s.refused), (1, 1, 1));
    assert_eq!(s.by_tool.get(TOOL_CHECK), Some(&1));
    // The journal names the check, never the output.
    let journal = std::fs::read_to_string(dir.join("journal.jsonl")).unwrap();
    assert!(journal.contains("\"subject\":\"touch\""));
    assert!(!journal.contains("echo"));
}

#[test]
fn a_call_left_started_by_a_restart_is_lost_and_not_run_again() {
    let dir = temp_dir("tools-lost");
    let mut ps = PolicyStore::open(temp_dir("tools-lost-policy")).unwrap();
    ps.set_check(exit_with("0")).unwrap();
    ps.grant("task-1", &[TOOL_CHECK.into()], &["exit-0".into()], &[])
        .unwrap();
    {
        let mut log = CallLog::open(&dir).unwrap();
        begin(
            ps.policy(),
            &mut log,
            &call("task-1", TOOL_CHECK, json!({"check_id": "exit-0"})),
        )
        .unwrap();
        // The process stops here: no end.
    }
    let log = CallLog::open(&dir).unwrap();
    let s = log.summary("task-1");
    assert_eq!((s.started, s.lost, s.done), (1, 1, 0));
    // Opening again adds nothing.
    drop(log);
    let log = CallLog::open(&dir).unwrap();
    assert_eq!(log.summary("task-1").lost, 1);
}

#[test]
fn checks_report_exit_codes_and_are_bounded_in_time_and_output() {
    let (ctx, _ws) = task_context("tools-exec");
    let run = |c: Check, cancel: &CancelToken| execute(&Plan::RunCheck(c), &ctx, cancel);

    let ok = run(exit_with("0"), &CancelToken::new());
    assert_eq!(ok.ended, Ended::Done { code: Some(0) });
    assert_eq!(ok.result["passed"], true);
    assert!(ok.result["stdout"].as_str().unwrap().contains("out"));
    let failing = run(exit_with("3"), &CancelToken::new());
    assert_eq!(failing.ended, Ended::Done { code: Some(3) });
    assert!(failing.is_error);

    // Timeout: the tree is killed, the time is bounded.
    let mut slow = check("slow", &["sleep", "30"], &["ping", "-n", "31", "127.0.0.1"]);
    slow.timeout_ms = 500;
    let t = Instant::now();
    let out = run(slow.clone(), &CancelToken::new());
    assert_eq!(out.ended, Ended::TimedOut);
    assert!(t.elapsed().as_secs() < 10);

    // Cancel.
    slow.timeout_ms = 30_000;
    let cancel = CancelToken::new();
    let c2 = cancel.clone();
    std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_millis(300));
        c2.cancel();
    });
    let t = Instant::now();
    assert_eq!(run(slow, &cancel).ended, Ended::Cancelled);
    assert!(t.elapsed().as_secs() < 10);

    // Output past the limit is cut in the middle and counted.
    let mut loud = check(
        "loud",
        &[
            "sh",
            "-c",
            "i=0; while [ $i -lt 3000 ]; do echo 0123456789; i=$((i+1)); done",
        ],
        &["cmd", "/C", "for /L %i in (1,1,3000) do @echo 0123456789"],
    );
    loud.max_output_bytes = 1000;
    let out = run(loud, &CancelToken::new());
    assert!(out.omitted_bytes > 20_000, "{}", out.omitted_bytes);
    assert!(out.result["stdout"].as_str().unwrap().len() < 1200);

    // A program that does not exist: failed, nothing ran.
    let missing = check(
        "missing",
        &["deck-no-such-program"],
        &["deck-no-such-program"],
    );
    assert!(matches!(
        run(missing, &CancelToken::new()).ended,
        Ended::Failed { .. }
    ));

    // The check gets a minimal environment, not this process's.
    let env = check("env", &["env"], &["cmd", "/C", "set"]);
    let out = run(env, &CancelToken::new());
    let text = out.result["stdout"].as_str().unwrap().to_string();
    assert!(text.to_uppercase().contains("PATH="));
    assert!(!text.contains("CARGO_MANIFEST_DIR"), "{text}");
}

#[test]
fn a_checks_folder_stays_inside_the_workspace() {
    let (ctx, ws) = task_context("tools-cwd");
    let mut c = exit_with("0");
    c.cwd = "sub".into();
    assert!(!execute(&Plan::RunCheck(c.clone()), &ctx, &CancelToken::new()).is_error);
    c.cwd = "missing".into();
    assert!(matches!(
        execute(&Plan::RunCheck(c.clone()), &ctx, &CancelToken::new()).ended,
        Ended::Failed { .. }
    ));
    // A link that leads out of the workspace is refused.
    let outside = temp_dir("tools-cwd-outside");
    #[cfg(unix)]
    let linked = std::os::unix::fs::symlink(&outside, ws.join("out")).is_ok();
    #[cfg(windows)]
    let linked = std::os::windows::fs::symlink_dir(&outside, ws.join("out")).is_ok();
    if linked {
        c.cwd = "out".into();
        let out = execute(&Plan::RunCheck(c), &ctx, &CancelToken::new());
        assert!(
            matches!(out.ended, Ended::Failed { .. }),
            "{:?}",
            out.result
        );
    } else {
        eprintln!("symlinks are not allowed here: the link case is skipped");
    }
}

#[test]
fn files_are_listed_and_read_through_the_context() {
    let (ctx, ws) = task_context("tools-files");
    let out = execute(&Plan::ListArtifacts, &ctx, &CancelToken::new());
    let files = out.result["files"].as_array().unwrap();
    assert_eq!(files.len(), 1);
    assert_eq!(files[0]["path"], "report.md");
    let id = files[0]["id"].as_str().unwrap().to_string();
    let out = execute(
        &Plan::ReadArtifact {
            id: id.clone(),
            offset: 0,
            len: 8,
        },
        &ctx,
        &CancelToken::new(),
    );
    assert_eq!(out.result["text"], "# Report");
    let out = execute(
        &Plan::ReadArtifact {
            id: "a-unknown".into(),
            offset: 0,
            len: 8,
        },
        &ctx,
        &CancelToken::new(),
    );
    assert!(out.is_error);
    // Changed since it was linked: not served.
    std::fs::write(ws.join("report.md"), "changed").unwrap();
    let out = execute(
        &Plan::ReadArtifact {
            id,
            offset: 0,
            len: 8,
        },
        &ctx,
        &CancelToken::new(),
    );
    assert!(out.is_error);
    assert!(
        out.result["error"].as_str().unwrap().contains("changed"),
        "{:?}",
        out.result
    );
}

#[test]
fn the_mcp_server_lists_the_catalog_and_hands_calls_on() {
    let mut calls = Vec::new();
    let mut backend = |tool: &str, args: &Value| -> mcp::CallResult {
        calls.push((tool.to_string(), args.clone()));
        if tool == TOOL_CHECK {
            Err("not granted to this task: the check x".into())
        } else {
            Ok((json!({ "files": [] }), false))
        }
    };
    let init = mcp::handle(
        r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-06-18","capabilities":{},"clientInfo":{"name":"t","version":"0"}}}"#,
        &mut backend,
    )
    .unwrap();
    assert_eq!(init["result"]["protocolVersion"], "2025-06-18");
    assert!(init["result"]["capabilities"]["tools"].is_object());
    assert!(mcp::handle(
        r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#,
        &mut backend
    )
    .is_none());
    let list = mcp::handle(
        r#"{"jsonrpc":"2.0","id":2,"method":"tools/list"}"#,
        &mut backend,
    )
    .unwrap();
    let tools = list["result"]["tools"].as_array().unwrap();
    assert_eq!(tools.len(), catalog().len());
    assert!(tools.iter().all(|t| t["inputSchema"]["type"] == "object"));
    let ok = mcp::handle(
        r#"{"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"deck_artifacts","arguments":{}}}"#,
        &mut backend,
    )
    .unwrap();
    assert_eq!(ok["result"]["isError"], false);
    assert_eq!(ok["result"]["structuredContent"], json!({ "files": [] }));
    let refused = mcp::handle(
        r#"{"jsonrpc":"2.0","id":4,"method":"tools/call","params":{"name":"deck_check","arguments":{"check_id":"x"}}}"#,
        &mut backend,
    )
    .unwrap();
    assert_eq!(refused["result"]["isError"], true);
    assert!(refused["result"]["content"][0]["text"]
        .as_str()
        .unwrap()
        .starts_with("refused:"));
    let unknown = mcp::handle(
        r#"{"jsonrpc":"2.0","id":5,"method":"resources/list"}"#,
        &mut backend,
    )
    .unwrap();
    assert_eq!(unknown["error"]["code"], -32601);
    assert_eq!(calls.len(), 2);
}

#[test]
fn a_changed_check_stays_stale_when_other_grants_change() {
    let mut ps = PolicyStore::open(temp_dir("tools-renew")).unwrap();
    ps.set_check(exit_with("0")).unwrap();
    ps.grant("task-1", &[TOOL_CHECK.into()], &["exit-0".into()], &[])
        .unwrap();
    let mut changed = exit_with("0");
    changed.args.push("--more".into());
    ps.set_check(changed).unwrap();
    // The user ticks another tool: the changed check is not approved by it.
    ps.grant(
        "task-1",
        &[TOOL_CHECK.into(), TOOL_ARTIFACTS.into()],
        &["exit-0".into()],
        &[],
    )
    .unwrap();
    let run = call("task-1", TOOL_CHECK, json!({"check_id": "exit-0"}));
    assert_eq!(
        decide(ps.policy(), &run),
        Err(Refusal::StaleGrant("exit-0".into()))
    );
    // Only naming it again approves the check as it is now.
    ps.grant(
        "task-1",
        &[TOOL_CHECK.into(), TOOL_ARTIFACTS.into()],
        &["exit-0".into()],
        &["exit-0".into()],
    )
    .unwrap();
    assert!(decide(ps.policy(), &run).is_ok());
}

#[test]
fn the_journal_keeps_no_free_text_from_the_agent() {
    let dir = temp_dir("tools-label");
    let ps = PolicyStore::open(temp_dir("tools-label-policy")).unwrap();
    let mut log = CallLog::open(&dir).unwrap();
    let token = format!("sk-ant-api03-{}", "x9".repeat(30));
    for c in [
        call("task-1", &token, json!({})),
        call("task-1", TOOL_CHECK, json!({ token.clone(): 1 })),
        call("task-1", TOOL_CHECK, json!({ "check_id": token.clone() })),
    ] {
        assert!(begin(ps.policy(), &mut log, &c).is_err());
    }
    refuse_without_task(&mut log, &token);
    let journal = std::fs::read_to_string(dir.join("journal.jsonl")).unwrap();
    assert!(!journal.contains("sk-ant"), "{journal}");
    assert_eq!(label("deck_check"), "deck_check");
}

#[test]
fn reopening_the_log_leaves_running_calls_alone() {
    let dir = temp_dir("tools-reopen");
    let mut ps = PolicyStore::open(temp_dir("tools-reopen-policy")).unwrap();
    ps.set_check(exit_with("0")).unwrap();
    ps.grant("task-1", &[TOOL_CHECK.into()], &["exit-0".into()], &[])
        .unwrap();
    let id = {
        let mut log = CallLog::open(&dir).unwrap();
        let (id, _) = begin(
            ps.policy(),
            &mut log,
            &call("task-1", TOOL_CHECK, json!({"check_id": "exit-0"})),
        )
        .unwrap();
        id
    };
    let running = std::collections::HashSet::from([id.clone()]);
    let mut log = CallLog::open_except(&dir, &running).unwrap();
    assert_eq!(log.summary("task-1").lost, 0);
    let out = Outcome {
        result: json!({}),
        is_error: false,
        ended: Ended::Done { code: Some(0) },
        duration_ms: 1,
        output_bytes: 0,
        omitted_bytes: 0,
    };
    finish(&mut log, &id, &out).unwrap();
    let s = log.summary("task-1");
    assert_eq!((s.started, s.done, s.lost), (1, 1, 0));
}

#[test]
fn memory_tools_are_granted_checked_and_run_against_the_tasks_scope() {
    use deck_runtime::memory::{Asker, Kind, Memory, Scope};
    let mut ps = PolicyStore::open(temp_dir("tools-memory")).unwrap();
    ps.grant(
        "task-1",
        &[TOOL_MEMORY_SEARCH.into(), TOOL_MEMORY_NOTE.into()],
        &[],
        &[],
    )
    .unwrap();
    let p = ps.policy().clone();
    // Not granted to another task.
    assert!(matches!(
        decide(
            &p,
            &call("task-2", TOOL_MEMORY_SEARCH, json!({"query": "x"}))
        ),
        Err(Refusal::NotGranted(_))
    ));
    for bad in [
        json!({}),
        json!({"query": ""}),
        json!({"query": "x", "limit": 99}),
        json!({"query": "x", "other": 1}),
    ] {
        assert!(matches!(
            decide(&p, &call("task-1", TOOL_MEMORY_SEARCH, bad)),
            Err(Refusal::BadInput(_))
        ));
    }
    for bad in [
        json!({}),
        json!({"text": "x", "for_project": "yes"}),
        json!({"text": "x", "tags": [1]}),
    ] {
        assert!(matches!(
            decide(&p, &call("task-1", TOOL_MEMORY_NOTE, bad)),
            Err(Refusal::BadInput(_))
        ));
    }
    let plan = decide(
        &p,
        &call(
            "task-1",
            TOOL_MEMORY_NOTE,
            json!({"text": "the build needs zig", "for_project": true, "tags": ["build"]}),
        ),
    )
    .unwrap();
    assert_eq!(
        plan.subject().as_deref(),
        Some("(19 characters)"),
        "the journal keeps no free text"
    );

    let mut mem = Memory::open(temp_dir("tools-memory-store")).unwrap();
    mem.add_user(
        "acct-1",
        Scope::Project { path: "/w".into() },
        Kind::Rule,
        "build with cargo",
        &[],
        None,
    )
    .unwrap();
    mem.add_user(
        "acct-2",
        Scope::User,
        Kind::Rule,
        "build secretly",
        &[],
        None,
    )
    .unwrap();
    let asker = Asker {
        identity: "acct-1".into(),
        project: Some("/w".into()),
        task: Some("task-1".into()),
    };
    let out = run_memory(&plan, &mut mem, &asker);
    assert!(!out.is_error, "{:?}", out.result);
    assert_eq!(out.result["verified"], false);
    let search = decide(
        &p,
        &call("task-1", TOOL_MEMORY_SEARCH, json!({"query": "build"})),
    )
    .unwrap();
    let out = run_memory(&search, &mut mem, &asker);
    let recs = out.result["records"].as_array().unwrap();
    let texts: Vec<&str> = recs.iter().map(|r| r["text"].as_str().unwrap()).collect();
    assert_eq!(texts, ["build with cargo", "the build needs zig"]);
    assert_eq!(
        (recs[0]["verified"].as_bool(), recs[1]["verified"].as_bool()),
        (Some(true), Some(false))
    );
}
