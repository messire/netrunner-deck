//! The real process executor. Harmless commands in a temporary directory.

mod common;

use std::time::{Duration, Instant};

use common::*;
use deck_runtime::*;

fn run(exec: &ProcessExecutor, command: &str, timeout_ms: u64) -> ShellOutput {
    exec.run(
        &ShellRequest {
            command: command.into(),
            timeout: Duration::from_millis(timeout_ms),
        },
        &CancelToken::new(),
    )
    .unwrap()
}

#[test]
fn exit_code_and_both_streams() {
    let work = temp_dir("proc-streams");
    let exec = ProcessExecutor::new(&work);
    let out = run(&exec, "echo out && echo err 1>&2 && exit 3", 10_000);
    assert_eq!(out.status, ShellStatus::Exited { code: Some(3) });
    assert!(out.stdout.contains("out"), "{out:?}");
    assert!(out.stderr.contains("err"), "{out:?}");
}

#[test]
fn runs_in_the_working_directory() {
    let work = temp_dir("proc-cwd");
    std::fs::write(work.join("marker-file.txt"), "x").unwrap();
    let exec = ProcessExecutor::new(&work);
    let list = if cfg!(windows) { "dir /b" } else { "ls" };
    let out = run(&exec, list, 10_000);
    assert!(out.stdout.contains("marker-file.txt"), "{out:?}");
}

#[test]
fn output_is_capped_keeping_head_and_tail() {
    let work = temp_dir("proc-cap");
    let exec = ProcessExecutor::new(&work).with_max_output_bytes(200);
    let command = if cfg!(windows) {
        "echo FIRST& for /L %i in (1,1,500) do @echo line %i"
    } else {
        "echo FIRST; i=1; while [ $i -le 500 ]; do echo line $i; i=$((i+1)); done"
    };
    let out = run(&exec, command, 30_000);
    assert!(out.stdout_omitted > 0);
    assert!(out.stdout.starts_with("FIRST"), "{}", out.stdout);
    assert!(out.stdout.contains("bytes omitted"));
    assert!(
        out.stdout.trim_end().ends_with("line 500"),
        "{}",
        out.stdout
    );
    assert!(out.stdout.len() < 300);
}

#[test]
fn timeout_kills_the_whole_tree() {
    let work = temp_dir("proc-timeout");
    let exec = ProcessExecutor::new(&work);
    // A child in the background writes a marker after ~2 s; the command
    // itself would run 30 s.
    let command = if cfg!(windows) {
        format!(
            "start /b cmd /c \"ping -n 3 127.0.0.1 >nul & echo x > marker.txt\" & {}",
            long_command(30)
        )
    } else {
        format!("(sleep 2; echo x > marker.txt) & {}", long_command(30))
    };
    let started = Instant::now();
    let out = run(&exec, &command, 500);
    assert_eq!(out.status, ShellStatus::TimedOut);
    assert!(started.elapsed() < Duration::from_secs(10));
    std::thread::sleep(Duration::from_secs(4));
    assert!(
        !work.join("marker.txt").exists(),
        "a child survived the timeout"
    );
}

#[test]
fn background_children_end_with_the_command() {
    let work = temp_dir("proc-leftover");
    let exec = ProcessExecutor::new(&work);
    let command = if cfg!(windows) {
        "start /b cmd /c \"ping -n 3 127.0.0.1 >nul & echo x > marker.txt\" & exit 0"
    } else {
        "(sleep 2; echo x > marker.txt) > /dev/null 2>&1 & exit 0"
    };
    let out = run(&exec, command, 10_000);
    assert_eq!(out.status, ShellStatus::Exited { code: Some(0) });
    std::thread::sleep(Duration::from_secs(4));
    assert!(
        !work.join("marker.txt").exists(),
        "a child outlived the command"
    );
}

#[test]
fn cancel_kills_the_command() {
    let work = temp_dir("proc-cancel");
    let exec = ProcessExecutor::new(&work);
    let cancel = CancelToken::new();
    let trigger = cancel.clone();
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(300));
        trigger.cancel();
    });
    let started = Instant::now();
    let out = exec
        .run(
            &ShellRequest {
                command: long_command(30),
                timeout: Duration::from_secs(60),
            },
            &cancel,
        )
        .unwrap();
    assert_eq!(out.status, ShellStatus::Cancelled);
    assert!(started.elapsed() < Duration::from_secs(10));
}

#[test]
fn parent_environment_is_not_passed_on() {
    const NAME: &str = "DECK_RUNTIME_TEST_SECRET";
    const VALUE: &str = "s3cr3t-must-not-leak";
    std::env::set_var(NAME, VALUE);
    let work = temp_dir("proc-env");
    let exec = ProcessExecutor::new(&work);
    let command = if cfg!(windows) {
        format!("echo [%{NAME}%] & set")
    } else {
        format!("echo \"[${NAME}]\"; env")
    };
    let out = run(&exec, &command, 10_000);
    assert!(!out.stdout.contains(VALUE), "{}", out.stdout);
    assert!(minimal_env().iter().all(|(k, _)| k != NAME));

    // Nor does it reach the journal through a session.
    let dir = temp_dir("proc-env-session");
    let provider = std::sync::Arc::new(ScriptedProvider::new([
        calls(vec![shell("c1", &command)]),
        answer("done"),
    ]));
    let session = Session::create(
        &dir,
        config(),
        provider,
        std::sync::Arc::new(ProcessExecutor::new(&work)),
    )
    .unwrap();
    session.run_turn("show env", &CancelToken::new()).unwrap();
    let journal = std::fs::read_to_string(dir.join("journal.jsonl")).unwrap();
    assert!(journal.contains("exit code: 0"));
    assert!(!journal.contains(VALUE));
}

#[test]
fn explicit_environment() {
    let work = temp_dir("proc-explicit-env");
    let mut env = minimal_env();
    env.push(("DECK_RUNTIME_GIVEN".into(), "given-value".into()));
    let exec = ProcessExecutor::new(&work).with_env(env);
    let command = if cfg!(windows) {
        "echo %DECK_RUNTIME_GIVEN%"
    } else {
        "echo $DECK_RUNTIME_GIVEN"
    };
    assert!(run(&exec, command, 10_000).stdout.contains("given-value"));
}

#[test]
fn missing_working_directory_is_a_spawn_error() {
    let work = temp_dir("proc-missing").join("does-not-exist");
    let exec = ProcessExecutor::new(&work);
    let err = exec
        .run(
            &ShellRequest {
                command: "echo hi".into(),
                timeout: Duration::from_secs(5),
            },
            &CancelToken::new(),
        )
        .unwrap_err();
    assert!(matches!(err, ExecError::Spawn(_)));
}
