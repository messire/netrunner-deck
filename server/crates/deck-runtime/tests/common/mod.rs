#![allow(dead_code)]

pub mod stand_in;

use std::path::PathBuf;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use deck_runtime::*;
use serde_json::json;

/// A fresh, empty directory under the system temp dir.
pub fn temp_dir(name: &str) -> PathBuf {
    static NEXT: AtomicU32 = AtomicU32::new(0);
    let dir = std::env::temp_dir()
        .join("deck-runtime-tests")
        .join(format!(
            "{name}-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::SeqCst)
        ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

pub fn config() -> SessionConfig {
    SessionConfig {
        system: "test system layer".into(),
        limits: Limits::default(),
        pricing: None,
    }
}

pub fn shell(id: &str, command: &str) -> ToolCall {
    ToolCall {
        id: id.into(),
        name: SHELL_TOOL.into(),
        arguments: json!({ "command": command }),
    }
}

pub fn usage(input: u64, output: u64) -> Usage {
    Usage {
        input_tokens: Some(input),
        output_tokens: Some(output),
        cache_read_tokens: Some(0),
        cache_write_tokens: Some(0),
    }
}

pub fn calls(tool_calls: Vec<ToolCall>) -> Step {
    Step::Respond(ModelResponse {
        text: String::new(),
        tool_calls,
        usage: usage(10, 5),
        stop_reason: StopReason::ToolUse,
        provider_state: None,
    })
}

pub fn answer(text: &str) -> Step {
    Step::Respond(final_response(text))
}

pub fn final_response(text: &str) -> ModelResponse {
    ModelResponse {
        text: text.into(),
        tool_calls: Vec::new(),
        usage: usage(10, 5),
        stop_reason: StopReason::EndTurn,
        provider_state: None,
    }
}

pub fn exited(code: i32, stdout: &str) -> ShellOutput {
    ShellOutput {
        status: ShellStatus::Exited { code: Some(code) },
        stdout: stdout.into(),
        stderr: String::new(),
        stdout_omitted: 0,
        stderr_omitted: 0,
        duration: Duration::from_millis(1),
    }
}

type Reply = Box<dyn Fn(&ShellRequest) -> Result<ShellOutput, ExecError> + Send + Sync>;

/// An executor that runs nothing: it records requests and answers with
/// `reply`.
pub struct FakeExecutor {
    pub requests: Mutex<Vec<ShellRequest>>,
    reply: Reply,
}

impl FakeExecutor {
    pub fn new(
        reply: impl Fn(&ShellRequest) -> Result<ShellOutput, ExecError> + Send + Sync + 'static,
    ) -> Arc<Self> {
        Arc::new(Self {
            requests: Mutex::new(Vec::new()),
            reply: Box::new(reply),
        })
    }

    /// Echoes the command back as stdout, exit code 0.
    pub fn echo() -> Arc<Self> {
        Self::new(|r| Ok(exited(0, &format!("ran {}\n", r.command))))
    }

    pub fn commands(&self) -> Vec<String> {
        self.requests
            .lock()
            .unwrap()
            .iter()
            .map(|r| r.command.clone())
            .collect()
    }
}

impl Executor for FakeExecutor {
    fn run(&self, request: &ShellRequest, _cancel: &CancelToken) -> Result<ShellOutput, ExecError> {
        self.requests.lock().unwrap().push(request.clone());
        (self.reply)(request)
    }
}

/// A command that runs for about `secs` seconds.
pub fn long_command(secs: u32) -> String {
    if cfg!(windows) {
        format!("ping -n {} 127.0.0.1 >nul", secs + 1)
    } else {
        format!("sleep {secs}")
    }
}
