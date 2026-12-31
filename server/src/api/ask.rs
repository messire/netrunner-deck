//! One question to Claude and one answer: no tools, no session, no project.
//! The bots of this node ask this way (`construct`), and a plugin does with
//!
//! * `deck.ask {system, prompt, model?, within_ms?, cwd?, component?, origin?,
//!   for?}` → `{text}`; errors: `limit` (the account's usage limit),
//!   `timeout`, `failed`, `denied` (the policy of `cwd`, the folder the prompt
//!   is about). The last three only say whose question it is, for
//!   `deck.usage`: `slack`, `slack`, `styling`.
//!
//! Always on the subscription of the machine's active account, never with an
//! API key or another provider, and never tried again here. Six questions of
//! plugins run at a time; waiting for a turn counts as part of the time.

use std::io::{BufRead, BufReader, Read, Write};
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::RecvTimeoutError;
use std::sync::{Condvar, Mutex, PoisonError};
use std::time::{Duration, Instant};

use deck_constructs::migrate::{Called, Found, Look};
use deck_constructs::profile::{self, PARTIAL};
use deck_constructs::{runs, sandbox, AskError, Sign, Whole};
use deck_usage::record::Who;
use deck_usage::recorder::{is_partial, Recorder};
use deck_usage::stage;
use deck_work::limited::Limited;
use serde_json::{json, Value};

use crate::thread_spawn::spawn_named;

const METHOD: &str = "deck.ask";
const AT_ONCE: usize = 6;
const WITHIN: Duration = Duration::from_secs(30);
const WITHIN_MOST: Duration = Duration::from_secs(120);

/// The program's name as it can be started here.
pub(crate) fn claude() -> Option<&'static str> {
    let names: &[&str] = if cfg!(windows) {
        &["claude.exe", "claude.cmd"]
    } else {
        &["claude"]
    };
    names
        .iter()
        .copied()
        .find(|n| deck_constructs::run::has_program(n, Path::new("")))
}

fn too_long(within: Duration) -> String {
    match within.as_secs() {
        s if s >= 120 => format!("no answer within {} minutes", s / 60),
        s => format!("no answer within {s} seconds"),
    }
}

/// May Claude have what is in `folder` now, by the policy (ADR 0018)? Asked
/// again when it is asked again: the account may be another one then.
pub(super) fn may_have(folder: &str, model: Option<&str>) -> Result<(), AskError> {
    crate::api::policy::may_send(folder, model).map_err(|reason| AskError::Later {
        reason,
        until_ms: None,
    })
}

/// Claude's answer, or why there is none. Nothing it started stays behind.
pub(crate) fn claude_answers(
    who: Who,
    system: &str,
    prompt: &str,
    model: Option<&str>,
    within: Duration,
    stop: &AtomicBool,
) -> Result<(String, Value), AskError> {
    let failed = |e: String| AskError::Failed(e);
    // An empty folder: no project's CLAUDE.md, settings or files.
    let dir = crate::api::socket_path().with_file_name("construct-ask");
    std::fs::create_dir_all(&dir).map_err(|e| failed(e.to_string()))?;
    let program = claude().ok_or_else(|| failed("Claude Code is not on this node".into()))?;
    let mut command = crate::noninteractive_process::command(program);
    command
        .args(["-p", "--tools", "", "--strict-mcp-config"])
        .args(["--disable-slash-commands", "--no-session-persistence"])
        .args(["--setting-sources", "", "--output-format", "stream-json"])
        .args(["--verbose", PARTIAL, "--system-prompt", system])
        .current_dir(&dir)
        .env_remove(crate::api::SOCKET_PATH_ENV_VAR);
    if let Some(m) = model.filter(|m| !m.is_empty()) {
        command.args(["--model", m]);
    }
    // With the answer here there is nothing left to wait for.
    let root = crate::api::socket_path().with_file_name("constructs");
    let root = deck_constructs::run::canonical(&root).unwrap_or(root);
    let mark = runs::mark(&root, "ask", "-", &runs::random());
    let asked = Asked {
        mark: &mark,
        prompt,
        within,
        who,
    };
    run(command, asked, stop, &|_| {}, &mut |v| {
        Ok((v["type"] == "result").then(|| v.clone()))
    })
    .and_then(|r| Ok((text_of(&r)?, cost_of(&r))))
}

/// A bot's whole Claude Code (`work.agent.workspace`): as a chat in BYPASS in
/// that folder, with the user's settings, skills and connectors, and ICE as
/// in every chat. One run, no session kept: what lasts, its skill writes down.
pub(crate) fn claude_works(whole: &Whole, stop: &AtomicBool) -> Result<String, AskError> {
    let system = match &whole.told {
        Some(more) => format!("{WHOLE_SYSTEM}\n\n{more}"),
        None => WHOLE_SYSTEM.into(),
    };
    // (Its files go when this is over, after all it started.)
    let (command, own) = whole_command(whole, "bypassPermissions", Some(&system))?;
    let (mut servers, mut looked) = (Vec::new(), false);
    // The end of the output ends the run, not the first result: what it
    // started in the background may still bring a second one.
    let asked = Asked {
        mark: &whole.mark,
        prompt: whole.prompt,
        within: whole.within,
        who: of_bot(&whole.run),
    };
    let r = session(command, asked, stop, whole.on, &mut |v| {
        if v["type"] == "system" && v["subtype"] == "init" {
            (whole.on)(Sign::Init(v));
            servers = servers_of(v);
            missing(whole, own.as_ref(), v)?;
            looked = true;
        }
        // Not known is not as asked for.
        if own.is_some() && !looked && v["type"] == "assistant" {
            let why = "Claude Code works without having said what it has at hand";
            return Err(AskError::Failed(why.into()));
        }
        // A service that is asked again and again says nothing new.
        if v["subtype"] != "api_retry" {
            (whole.on)(Sign::Heard);
        }
        for (n, used) in calls_of(v, &servers).iter().enumerate() {
            if n == 0 {
                (whole.on)(Sign::Working);
            }
            (whole.on)(Sign::Used(used));
        }
        Ok(None)
    });
    // What a bot of before starts in a session of its own lives on, as it
    // always did.
    if !crate::api::construct::as_before(&whole.run.bot, Some(whole.run.version)) {
        sandbox::sweep(&whole.mark);
    }
    let r = r?;
    // The service is down for a moment: no fault of the bot's.
    if deck_agent::meter::api_failure(&r) {
        return Err(AskError::Later {
            reason: "Claude cannot be reached".into(),
            until_ms: None,
        });
    }
    text_of(&r)
}

/// What this line calls, by name. From its first tool on, a session may have
/// changed something.
fn calls_of(v: &Value, servers: &[String]) -> Vec<String> {
    let content = v.pointer("/message/content").and_then(Value::as_array);
    let content = content.filter(|_| v["type"] == "assistant");
    let calls = content.into_iter().flatten();
    calls
        .filter(|b| b["type"] == "tool_use")
        .map(|b| profile::used(b["name"].as_str().unwrap_or("?"), &b["input"], servers))
        .collect()
}

/// The names of its MCP servers, by its first word.
fn servers_of(init: &Value) -> Vec<String> {
    let all = init["mcp_servers"].as_array().into_iter().flatten();
    all.filter_map(|s| s["name"].as_str().map(str::to_string))
        .collect()
}

/// Starts it, reads what it has at hand and ends it before it works.
pub(crate) fn claude_looks(whole: &Whole, stop: &AtomicBool) -> Result<String, AskError> {
    // Harmless, should it get that far.
    let (command, own) = whole_command(whole, "plan", None)?;
    let asked = Asked {
        mark: &whole.mark,
        prompt: "Answer OK. Call no tool.",
        within: whole.within.min(Duration::from_secs(120)),
        who: of_bot(&whole.run),
    };
    run(command, asked, stop, whole.on, &mut |v| {
        if v["type"] != "system" || v["subtype"] != "init" {
            return Ok(None);
        }
        missing(whole, own.as_ref(), v)?;
        let mut found = vec![format!(
            "Claude Code {} starts in {}",
            v["claude_code_version"].as_str().unwrap_or("?"),
            whole.folder
        )];
        found.extend(whole.command.map(|c| format!("/{c} is there")));
        found.extend(whole.connectors.iter().map(|c| format!("{c} is there")));
        if own.is_some() {
            found.push("it has the harness of its own and nothing else of the user's".into());
        }
        found.push("nothing was run: a trial cannot hold it from writing".into());
        Ok(Some(json!({ "result": found.join("; ") })))
    })
    .and_then(|r| text_of(&r))
}

/// What a bot of before is there for (`deck_constructs::migrate`): it may
/// read files of the bot's folder and call the named connector tools, which
/// only read. No setting, rule, hook or plugin of the user allows it more.
pub(crate) fn claude_sorts(look: &Look, stop: &AtomicBool) -> Result<Found, AskError> {
    let failed = |e: String| AskError::Failed(e);
    let program = claude().ok_or_else(|| failed("Claude Code is not on this node".into()))?;
    let empty = crate::api::socket_path().with_file_name("construct-ask");
    std::fs::create_dir_all(&empty).map_err(|e| failed(e.to_string()))?;
    if let Some(folder) = look.folder {
        may_have(folder, None)?;
    }
    let folder = look.folder.map(Path::new).filter(|f| f.is_dir());
    // ICE looks at every call too.
    let ice = crate::ice_settings_file().map_err(failed)?;
    let mut command = crate::noninteractive_process::command(program);
    command
        .args(["-p", "--permission-mode", "dontAsk"])
        .args(["--tools", "Read,Grep,Glob"])
        .args(["--allowedTools", &look.tools.join(",")])
        .args(["--setting-sources", "", "--disable-slash-commands"])
        .args(["--settings", &ice])
        .args(["--no-session-persistence", "--output-format", "stream-json"])
        .args(["--verbose", PARTIAL, "--system-prompt", look.system])
        .current_dir(folder.unwrap_or(&empty))
        .env(
            crate::api::SOCKET_PATH_ENV_VAR,
            crate::api::socket_path().as_os_str(),
        )
        .env_remove(crate::integration::HERDR_PANE_ID_ENV_VAR);
    // Where the user's commands say what a prompt such as `/review` does.
    let own = deck_accounts::home_dir().map(|h| h.join(".claude"));
    for dir in ["skills", "commands"] {
        if let Some(dir) = own.as_ref().map(|o| o.join(dir)).filter(|d| d.is_dir()) {
            command.arg("--add-dir").arg(dir);
        }
    }
    let root = crate::api::socket_path().with_file_name("constructs");
    let root = deck_constructs::run::canonical(&root).unwrap_or(root);
    let token = runs::random();
    let mark = runs::mark(&root, "sort", "-", &token);
    let mut calls = Vec::new();
    let asked = Asked {
        mark: &mark,
        prompt: look.prompt,
        within: look.within,
        who: of_component("constructs", None, stage::SERVICE),
    };
    let r = run(command, asked, stop, &|_| {}, &mut |v| {
        note_calls(v, &mut calls);
        Ok(None)
    });
    crate::api::guard::round_over(&token);
    let r = r?;
    if deck_agent::meter::api_failure(&r) {
        return Err(AskError::Later {
            reason: "Claude cannot be reached".into(),
            until_ms: None,
        });
    }
    let calls = calls.into_iter().map(|(_, c)| c).collect();
    Ok(Found {
        text: text_of(&r)?,
        calls,
    })
}

/// Every call a line of the stream tells of, and how it ended, by its id.
pub(super) fn note_calls(v: &Value, calls: &mut Vec<(String, Called)>) {
    let content = v.pointer("/message/content").and_then(Value::as_array);
    for b in content.into_iter().flatten() {
        if b["type"] == "tool_use" {
            let called = Called {
                tool: b["name"].as_str().unwrap_or("").into(),
                input: b["input"].to_string(),
                ..Default::default()
            };
            calls.push((b["id"].as_str().unwrap_or("").into(), called));
        } else if b["type"] == "tool_result" {
            let id = b["tool_use_id"].as_str().unwrap_or("");
            if let Some((_, c)) = calls.iter_mut().find(|(i, _)| !i.is_empty() && i == id) {
                c.ok = b["is_error"] != true;
            }
        }
    }
}

pub(super) const WHOLE_SYSTEM: &str = "You run as an automatic bot of Deck: started on a schedule, with nobody to read along or answer. \
Do one round of the work and end; the next round starts by itself, in a new session that remembers nothing of this one, so \
whatever it has to know goes into the files your instructions name. Start no loop, schedule or background work that outlives \
your answer. Your last message goes into the bot's history: say in a few lines what you did. When there was nothing to do, \
answer exactly [skip]. When a tool or connector you need does not work, change nothing half-way and answer [failed] and why. \
Work you hand to a subagent belongs to this round: wait for it.";

/// What the run needs and `init` does not have.
fn missing(whole: &Whole, own: Option<&Limited>, init: &Value) -> Result<(), AskError> {
    if let (Some(harness), Some(own)) = (whole.harness, own) {
        let (has, judged) = profile::verdict(harness, whole.connectors, &own.given, init);
        (whole.on)(Sign::Has(&has));
        judged.map_err(AskError::Failed)?;
    }
    if let Some(c) = whole.command {
        if !profile::has_command(init, c, own.is_some()) {
            return Err(AskError::Failed(format!("there is no /{c} on this node")));
        }
    }
    for name in whole.connectors {
        let status = init["mcp_servers"]
            .as_array()
            .and_then(|l| l.iter().find(|s| s["name"].as_str() == Some(name)))
            .map(|s| s["status"].as_str().unwrap_or("unknown"));
        match status {
            // `pending`: it still connects, and the first use waits for it.
            Some("connected" | "pending") => {}
            Some(s) => return Err(AskError::Failed(format!("{name} is not connected ({s})"))),
            None => {
                return Err(AskError::Failed(format!(
                    "{name} is not among this node's connectors"
                )))
            }
        }
    }
    Ok(())
}

/// `claude -p` counts as an SDK host, where Claude Code leaves the claude.ai
/// Artifact tools off unless asked; a chat and a whole Claude Code want them.
/// An explicit CLAUDE_CODE_ARTIFACT (e.g. 0) in the environment wins.
pub(crate) fn with_artifact_tools(command: &mut Command) {
    if std::env::var_os("CLAUDE_CODE_ARTIFACT").is_none() {
        command.env("CLAUDE_CODE_ARTIFACT", "1");
    }
}

/// The start of a whole Claude Code, and the files of a harness of its own:
/// they have to stay as long as it runs.
fn whole_command(
    whole: &Whole,
    mode: &str,
    system: Option<&str>,
) -> Result<(Command, Option<Limited>), AskError> {
    for folder in [Some(whole.folder), whole.also].into_iter().flatten() {
        may_have(folder, whole.model)?;
    }
    let program =
        claude().ok_or_else(|| AskError::Failed("Claude Code is not on this node".into()))?;
    // Without ICE a bot would have fewer guards than a chat: then rather not at all.
    let ice = crate::ice_settings_file().map_err(AskError::Failed)?;
    let own = whole.harness.map(|h| {
        let system = system.unwrap_or(WHOLE_SYSTEM);
        crate::api::harness::limited_for(whole, h, &ice, system).map(|made| (h, made))
    });
    let own = own.transpose().map_err(AskError::Failed)?;
    let start = profile::Start {
        mode,
        ice: &ice,
        also: whole.also,
        model: whole.model,
        system,
        connectors: whole.connectors,
        own: own.as_ref().map(|(h, made)| (*h, &made.placed)),
    };
    let mut command = crate::noninteractive_process::command(program);
    command
        .args(profile::args(&start))
        .current_dir(whole.folder)
        // The hook asks this server; the run itself is no pane.
        .env(
            crate::api::SOCKET_PATH_ENV_VAR,
            crate::api::socket_path().as_os_str(),
        )
        .env_remove(crate::integration::HERDR_PANE_ID_ENV_VAR)
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("GCM_INTERACTIVE", "never")
        .envs(profile::env(own.as_ref().map(|(_, made)| &made.placed)));
    with_artifact_tools(&mut command);
    Ok((command, own.map(|(_, made)| made)))
}

/// Why a call has to wait when the plan's limit refused it: the reset said
/// with it, if any, is that of the account's 5-hour or weekly window.
pub(crate) const AT_LIMIT: &str = "the account's usage limit is reached";
/// The same, but the reset is that of another limit, such as one model's.
pub(crate) const AT_OTHER_LIMIT: &str = "a usage limit is reached";

/// A run of `claude`: what finds its processes, what it is to do within what
/// time, and whose it is.
pub(super) struct Asked<'a> {
    pub(super) mark: &'a str,
    pub(super) prompt: &'a str,
    pub(super) within: Duration,
    pub(super) who: Who,
}

fn of_bot(run: &deck_constructs::RunRef) -> Who {
    let task = crate::api::usage::bot_task(&run.bot, run.task.as_deref());
    Who {
        cons: Some(format!("construct/{}", run.bot)),
        task: Some(task),
        stage: Some(stage::MONITORING.into()),
        src: Some("schedule".into()),
        by: deck_usage::bots::by(&run.bot, &run.run),
        acct: None,
    }
}

/// The same, asked by the engine itself.
pub(crate) fn of_asker(asker: &deck_constructs::Asker) -> Who {
    let who = of_bot(asker.run);
    match asker.checks {
        true => who,
        false => Who {
            stage: Some(stage::SERVICE.into()),
            src: Some("internal".into()),
            ..who
        },
    }
}

pub(crate) fn of_component(name: &str, src: Option<String>, stage: &str) -> Who {
    Who {
        cons: Some(format!("component/{name}")),
        src: Some(src.unwrap_or_else(|| "internal".into())),
        stage: Some(stage.into()),
        ..Default::default()
    }
}

/// Whose question a plugin asks, as far as it says so.
fn of_plugin(params: &Value) -> Who {
    use crate::api::usage::word;
    let name = word(params.get("component")).unwrap_or_else(|| "plugin".into());
    let stage = match (params.get("for").and_then(Value::as_str), name.as_str()) {
        (Some("styling"), _) => stage::STYLING,
        (_, "slack") => stage::MESSAGES,
        _ => stage::SERVICE,
    };
    of_component(&name, word(params.get("origin")), stage)
}

/// Runs `command` until `seen` has what it wants; else its last result, once
/// the output ends. One that is cut short has none, whatever it said before.
/// Its mark finds what of it left its process group.
pub(super) fn run(
    command: Command,
    asked: Asked,
    stop: &AtomicBool,
    on: &dyn Fn(Sign),
    seen: &mut dyn FnMut(&Value) -> Result<Option<Value>, AskError>,
) -> Result<Value, AskError> {
    let mark = asked.mark;
    let r = session(command, asked, stop, on, seen);
    sandbox::sweep(mark);
    r
}

/// As [`run`], but what made a session of its own is still there.
fn session(
    mut command: Command,
    asked: Asked,
    stop: &AtomicBool,
    on: &dyn Fn(Sign),
    seen: &mut dyn FnMut(&Value) -> Result<Option<Value>, AskError>,
) -> Result<Value, AskError> {
    let Asked {
        mark,
        prompt,
        within,
        mut who,
    } = asked;
    let until = Instant::now() + within;
    let failed = |e: String| AskError::Failed(e);
    command
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .env(deck_constructs::run::MARK_ENV, mark)
        .env_remove(crate::HERDR_ENV_VAR);
    // Subscription only: no API key or other provider to fall back to.
    for var in deck_agent::meter::PROVIDER_ENV {
        command.env_remove(var);
    }
    crate::platform::configure_status_command(&mut command);
    // (Before it starts: later it may be another one.)
    who.acct = crate::api::usage::login();
    let mut spent = Recorder::new(&runs::random(), who, deck_accounts::now_ms());
    let mut child = command
        .spawn()
        .map_err(|e| failed(format!("claude: {e}")))?;
    let mut tree = match crate::platform::StatusCommandGuard::for_child(&child) {
        Ok(tree) => tree,
        Err(e) => {
            let _ = child.kill();
            let _ = child.wait();
            return Err(failed(format!("claude: {e}")));
        }
    };
    on(Sign::Started(child.id()));
    let (mut stdin, stdout, mut stderr) = (
        child.stdin.take().expect("piped"),
        child.stdout.take().expect("piped"),
        child.stderr.take().expect("piped"),
    );
    let text = prompt.to_string();
    let writes = spawn_named("deck-ask-in", move || {
        let _ = stdin.write_all(text.as_bytes());
    });
    let (said, errors) = std::sync::mpsc::channel();
    let complains = spawn_named("deck-ask-err", move || {
        let mut text = String::new();
        let _ = stderr.read_to_string(&mut text);
        let _ = said.send(text);
    });
    let (tx, rx) = std::sync::mpsc::channel();
    let answers = spawn_named("deck-ask-out", move || {
        for line in BufReader::new(stdout).lines().map_while(Result::ok) {
            if let Ok(v) = serde_json::from_str::<Value>(&line) {
                if tx.send(v).is_err() {
                    return;
                }
            }
        }
    });
    if let Err(e) = writes.and(complains).and(answers) {
        tree.terminate();
        let _ = child.kill();
        let _ = child.wait();
        return Err(failed(format!("claude: {e}")));
    }
    let mut limited = None;
    let mut account_reset = None;
    let mut result = None;
    let mut refused = None;
    let mut last = None;
    let cut = loop {
        match rx.recv_timeout(Duration::from_millis(100)) {
            Ok(v) if is_partial(&v) => spent.hear(&v, deck_accounts::now_ms()),
            Ok(v) => {
                spent.hear(&v, deck_accounts::now_ms());
                if let Some(at) = deck_agent::meter::limit_reached(&v) {
                    limited = Some(at.or(limited.flatten()));
                    account_reset = deck_agent::meter::account_reset(&v).or(account_reset);
                }
                match seen(&v) {
                    Ok(None) if v["type"] == "result" => last = Some(v),
                    Ok(None) => {}
                    Ok(Some(v)) => {
                        result = Some(v);
                        break None;
                    }
                    Err(e) => {
                        refused = Some(e);
                        break None;
                    }
                }
            }
            Err(RecvTimeoutError::Disconnected) => {
                result = last.take();
                break None;
            }
            Err(RecvTimeoutError::Timeout) if stop.load(Ordering::Relaxed) => {
                break Some("stopped".to_string())
            }
            Err(RecvTimeoutError::Timeout) => {}
        }
        if Instant::now() > until {
            break Some(too_long(within));
        }
    };
    crate::api::usage::note(spent.over());
    // What it said is written down while all it started is still there: a
    // server that goes down from here on has lost nothing.
    if let Some(r) = &result {
        on(Sign::Cost(&cost_of(r)));
        if let (Ok(text), None, None) = (text_of(r), &refused, &limited) {
            on(Sign::Said(&text));
        }
    }
    tree.terminate();
    let _ = child.kill();
    let _ = child.wait();
    if let Some(e) = refused {
        return Err(e);
    }
    if let Some(at) = limited {
        let at = account_reset.or(at);
        let other = at.is_some() && account_reset.is_none();
        let reason = if other { AT_OTHER_LIMIT } else { AT_LIMIT };
        return Err(AskError::Later {
            reason: reason.into(),
            until_ms: at.map(|s| s.saturating_mul(1000)),
        });
    }
    if let Some(why) = cut {
        return Err(failed(why));
    }
    result.ok_or_else(|| {
        // What still lives may hold it open.
        let said = errors
            .recv_timeout(Duration::from_secs(2))
            .unwrap_or_default();
        let last = said.lines().last().unwrap_or("it ended without an answer");
        failed(last.chars().take(300).collect())
    })
}

/// What a `result` line says it cost. `usd` is what it would be by the price
/// list: on a subscription nobody pays that.
pub(super) fn cost_of(r: &Value) -> Value {
    let usage = |name: &str| r["usage"][name].as_u64();
    let mut out = json!({ "ai": 1 });
    for (name, v) in [
        ("in", usage("input_tokens")),
        ("out", usage("output_tokens")),
        ("cache_read", usage("cache_read_input_tokens")),
        ("cache_write", usage("cache_creation_input_tokens")),
        ("turns", r["num_turns"].as_u64()),
        ("ms", r["duration_ms"].as_u64()),
    ] {
        if let Some(n) = v {
            out[name] = n.into();
        }
    }
    if let Some(usd) = r["total_cost_usd"].as_f64() {
        out["usd"] = usd.into();
    }
    out
}

/// The words of a `result` line, or its error.
pub(super) fn text_of(r: &Value) -> Result<String, AskError> {
    let text = r["result"].as_str().unwrap_or("").to_string();
    if r["is_error"].as_bool() == Some(true) {
        let why: String = text.chars().take(300).collect();
        return Err(AskError::Failed(if why.is_empty() {
            "it ended on an error".into()
        } else {
            why
        }));
    }
    Ok(text)
}

/// A place among the questions that run at once.
struct Turn;

static TURNS: Mutex<usize> = Mutex::new(0);
static FREED: Condvar = Condvar::new();

impl Turn {
    fn take(within: Duration) -> Option<Turn> {
        let running = TURNS.lock().unwrap_or_else(PoisonError::into_inner);
        let (mut running, _) = FREED
            .wait_timeout_while(running, within, |n| *n >= AT_ONCE)
            .unwrap_or_else(PoisonError::into_inner);
        if *running >= AT_ONCE {
            return None;
        }
        *running += 1;
        Some(Turn)
    }
}

impl Drop for Turn {
    fn drop(&mut self) {
        *TURNS.lock().unwrap_or_else(PoisonError::into_inner) -= 1;
        FREED.notify_one();
    }
}

fn ask(params: &Value) -> Result<Value, (&'static str, String)> {
    let word = |name: &str| params.get(name).and_then(Value::as_str);
    let prompt = word("prompt")
        .filter(|p| !p.trim().is_empty())
        .ok_or(("invalid_params", "prompt is required".to_string()))?;
    let within = params
        .get("within_ms")
        .and_then(Value::as_u64)
        .map_or(WITHIN, Duration::from_millis)
        .min(WITHIN_MOST);
    if let Some(folder) = word("cwd") {
        crate::api::policy::may_send(folder, word("model")).map_err(|why| ("denied", why))?;
    }
    let until = Instant::now() + within;
    let late = || ("timeout", too_long(within));
    let _turn = Turn::take(within).ok_or_else(late)?;
    let left = until.saturating_duration_since(Instant::now());
    let (text, _) = claude_answers(
        of_plugin(params),
        word("system").unwrap_or(""),
        prompt,
        word("model"),
        left,
        &AtomicBool::new(false),
    )
    .map_err(|e| match e {
        AskError::Later { reason, .. } => ("limit", reason),
        AskError::Failed(_) if Instant::now() >= until => late(),
        AskError::Failed(why) => ("failed", why),
    })?;
    Ok(json!({ "text": text }))
}

/// The reply line for `deck.ask`; `None` for any other line.
pub(crate) fn handle(line: &str) -> Option<String> {
    if !line.contains(METHOD) {
        return None;
    }
    let request: Value = serde_json::from_str(line).ok()?;
    if request.get("method")?.as_str()? != METHOD {
        return None;
    }
    let id = request.get("id").cloned().unwrap_or(Value::Null);
    let params = request.get("params").cloned().unwrap_or(Value::Null);
    Some(
        match ask(&params) {
            Ok(r) => json!({ "id": id, "result": r }),
            Err((code, message)) => {
                json!({ "id": id, "error": { "code": code, "message": message } })
            }
        }
        .to_string(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_call_of_a_bot_names_its_run() {
        let run = deck_constructs::RunRef {
            bot: "bot-0a1b2c3d".into(),
            run: "18c.4".into(),
            ..Default::default()
        };
        let who = of_bot(&run);
        assert_eq!(who.cons.as_deref(), Some("construct/bot-0a1b2c3d"));
        assert_eq!(who.by.as_deref(), Some("bot-0a1b2c3d/18c.4"));
        assert_eq!(of_component("harness", None, "review").by, None);
    }

    #[test]
    fn one_question_too_many_waits_for_its_turn_and_no_longer() {
        let first = Turn::take(Duration::ZERO).expect("free");
        let _others: Vec<_> = (1..AT_ONCE)
            .map(|_| Turn::take(Duration::ZERO).expect("free"))
            .collect();
        assert!(Turn::take(Duration::from_millis(20)).is_none());
        drop(first);
        assert!(Turn::take(Duration::from_millis(20)).is_some());
    }

    #[test]
    fn a_whole_claude_needs_its_command_and_its_connectors() {
        let names = ["claude.ai Slack".to_string()];
        let whole = Whole {
            prompt: "/review",
            model: None,
            folder: "/srv",
            also: None,
            connectors: &names,
            harness: None,
            package: Path::new(""),
            command: Some("review"),
            within: Duration::from_secs(1),
            run: Default::default(),
            mark: String::new(),
            told: None,
            on: &|_| {},
        };
        let init = |status: &str, command: &str| {
            json!({ "slash_commands": [command],
                "mcp_servers": [{ "name": "claude.ai Slack", "status": status }] })
        };
        let why = |v: &Value| match missing(&whole, None, v) {
            Err(AskError::Failed(e)) => e,
            other => panic!("{other:?}"),
        };
        assert!(missing(&whole, None, &init("connected", "review")).is_ok());
        assert!(missing(&whole, None, &init("pending", "review")).is_ok());
        assert!(why(&init("needs-auth", "review")).contains("needs-auth"));
        assert!(why(&init("connected", "other")).contains("/review"));
        assert!(why(&json!({ "slash_commands": ["review"] })).contains("connectors"));
    }

    #[test]
    fn every_call_is_told_by_its_name() {
        let call =
            |name: &str, input: Value| json!({ "type": "tool_use", "name": name, "input": input });
        let line = json!({ "type": "assistant", "message": { "content": [
            { "type": "text", "text": "I look" }, call("Read", json!({ "file_path": "/secret" })),
            call("mcp__claude_ai_Slack__send", json!({})) ] } });
        let init = json!({ "mcp_servers": [{ "name": "claude.ai Slack", "status": "connected" }] });
        let said = calls_of(&line, &servers_of(&init));
        assert_eq!(said, ["Read", "mcp/claude.ai Slack"]);
        assert!(calls_of(&json!({ "type": "user" }), &[]).is_empty());
    }

    #[test]
    fn a_call_counts_as_done_only_when_its_result_is_no_error() {
        let mut calls = Vec::new();
        let used = |id: &str| json!({ "type": "tool_use", "id": id, "name": "get", "input": { "task_id": id } });
        let ended = |id: &str, error: bool| json!({ "type": "tool_result", "tool_use_id": id, "is_error": error });
        for content in [
            json!([used("a"), used("b"), used("c")]),
            json!([ended("a", false), ended("b", true)]),
        ] {
            note_calls(&json!({ "message": { "content": content } }), &mut calls);
        }
        let ok: Vec<bool> = calls.iter().map(|(_, c)| c.ok).collect();
        assert_eq!(ok, [true, false, false]);
        assert!(calls[0].1.input.contains("task_id"));
    }

    #[test]
    fn a_result_says_what_it_cost_as_far_as_it_does() {
        let r = json!({ "total_cost_usd": 0.5, "num_turns": 3, "usage": { "input_tokens": 7, "output_tokens": 2 } });
        assert_eq!(
            cost_of(&r),
            json!({ "ai": 1, "usd": 0.5, "turns": 3, "in": 7, "out": 2 })
        );
        assert_eq!(cost_of(&json!({})), json!({ "ai": 1 }));
    }

    #[test]
    fn pieces_of_a_message_are_no_sign_of_life() {
        let file = std::env::temp_dir().join(format!("deck-ask-{}.jsonl", std::process::id()));
        let lines = [
            json!({ "type": "system", "subtype": "init" }),
            json!({ "type": "stream_event", "event": { "type": "message_start", "message": {} } }),
            json!({ "type": "stream_event", "event": { "type": "message_delta" } }),
            json!({ "type": "result", "result": "done" }),
        ];
        let text: String = lines.iter().map(|l| format!("{l}\n")).collect();
        std::fs::write(&file, text).unwrap();
        let mut command = if cfg!(windows) {
            let mut c = Command::new("cmd");
            c.args(["/d", "/c", "type"]);
            c
        } else {
            Command::new("cat")
        };
        command.arg(&file);
        let asked = Asked {
            mark: "deck-ask-test",
            prompt: "",
            within: Duration::from_secs(20),
            who: Who::default(),
        };
        let mut heard = Vec::new();
        let r = session(command, asked, &AtomicBool::new(false), &|_| {}, &mut |v| {
            heard.push(v["type"].as_str().unwrap_or("").to_string());
            Ok(None)
        });
        assert_eq!(r.unwrap()["result"], "done");
        assert_eq!(heard, ["system", "result"]);
        let _ = std::fs::remove_file(file);
    }

    #[test]
    fn whose_question_it_is() {
        let run = deck_constructs::RunRef {
            bot: "news".into(),
            task: Some("7".into()),
            ..Default::default()
        };
        let who = |checks| of_asker(&deck_constructs::Asker { run: &run, checks });
        let is = |w: Who| (w.cons.unwrap(), w.stage.unwrap(), w.src.unwrap(), w.task);
        let (bot, task) = ("construct/news".to_string(), Some("bot/news/7".to_string()));
        assert_eq!(
            is(who(true)),
            (
                bot.clone(),
                "monitoring".into(),
                "schedule".into(),
                task.clone()
            )
        );
        assert_eq!(
            is(who(false)),
            (bot, "service".into(), "internal".into(), task)
        );
        for (params, cons, stage, src) in [
            (json!({}), "component/plugin", "service", "internal"),
            (
                json!({ "component": "slack", "origin": "slack" }),
                "component/slack",
                "messages",
                "slack",
            ),
            (
                json!({ "component": "slack", "for": "styling" }),
                "component/slack",
                "styling",
                "internal",
            ),
            (
                json!({ "component": "Any Text" }),
                "component/plugin",
                "service",
                "internal",
            ),
        ] {
            assert_eq!(
                is(of_plugin(&params)),
                (cons.into(), stage.into(), src.into(), None)
            );
        }
    }

    #[test]
    fn only_its_own_method_is_answered() {
        assert!(handle(r#"{"id":1,"method":"ping","params":{"x":"deck.ask"}}"#).is_none());
        let r = handle(r#"{"id":1,"method":"deck.ask","params":{"prompt":" "}}"#).unwrap();
        assert!(r.contains("invalid_params"), "{r}");
    }
}
