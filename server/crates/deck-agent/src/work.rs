//! The pure part of `deck-server work` (ADR 0007): its command line, the
//! states it reports and its text output. The server binary does the
//! requests (`server/src/deck_server/work.rs`).

use serde_json::{json, Value};

pub const USAGE: &str = "usage: deck-server work <command> [--json]
  start --title T [--key K] [--worktree] [--for review] [--cwd DIR] [--provider P] [--model M] TASK|-
                                                    open a session, TASK as its first message, T its name for the
                                                    user: 1-3 words, by meaning, in the language of the request
                                                    (--same-title: no context tells it from an open one);
                                                    with --key, your live session of that key gets TASK instead;
                                                    with --worktree, it works in its own branch and git worktree
                                                    made from the current commit (nothing is merged for you)
                                                    (--for review: it reviews work; only counts what that costs)
                                                    (--loop: TASK may be a /loop, for a bot the user wants to talk with)
  task [ID]                                         the task a session was started with (default: your own),
                                                    and its worktree, branch and base commit if it has one
  list [--all]                                      the sessions you started (--all: every one)
  wait ID... [--any] [--timeout S]                  until none is working (exit 0 idle, 2 timeout, 3 needs the user);
                                                    --any: until the first of them is not, so that you go on with its
                                                    result; then wait for the rest without it
  heavy [--what NAME] -- CMD ARGS...                run a build, a whole test set or the like when one of this
                                                    machine's heavy slots is free; ends with CMD's exit code
  result ID [--turn N]                              its last reply (--turn: the reply of its N-th turn)
  send ID TEXT                                      another message to it
  stop ID                                           interrupt its turn
  close ID... | --done                              stop and close sessions you started (--done: every idle one);
                                                    a worktree stays for review
  clean ID|BRANCH... | --done                       remove the worktrees of closed sessions you started; refused
                                                    while one has uncommitted changes or commits found nowhere else
  limits [--cycles N] [--depth N] [--workers N]     this server's limits on automatic work (give a value to set it;
                                                    --workers 0: no number of workers)
  meter                                             accounts, their use, your context";

#[derive(Debug, Default, PartialEq)]
pub struct Args {
    pub command: String,
    pub json: bool,
    pub all: bool,
    pub any: bool,
    pub done: bool,
    pub cwd: Option<String>,
    pub title: Option<String>,
    pub model: Option<String>,
    pub provider: Option<String>,
    pub key: Option<String>,
    pub worktree: bool,
    /// `--for review`: the session looks at the work of others.
    pub review: bool,
    pub same_title: bool,
    pub looped: bool,
    pub turn: Option<u64>,
    pub cycles: Option<u64>,
    pub depth: Option<u64>,
    pub workers: Option<u64>,
    pub timeout: Option<u64>,
    pub words: Vec<String>,
}

pub fn parse(args: &[String]) -> Result<Args, String> {
    let mut out = Args::default();
    let mut it = args.iter();
    let mut rest_is_text = false;
    while let Some(arg) = it.next() {
        if rest_is_text {
            out.words.push(arg.clone());
            continue;
        }
        let mut value = || {
            it.next()
                .cloned()
                .ok_or_else(|| format!("{arg} needs a value"))
        };
        match arg.as_str() {
            "--json" => out.json = true,
            "--all" => out.all = true,
            "--any" => out.any = true,
            "--done" => out.done = true,
            "--cwd" => out.cwd = Some(value()?),
            "--title" => out.title = Some(value()?),
            "--model" => out.model = Some(value()?),
            "--provider" => out.provider = Some(value()?),
            "--key" => out.key = Some(value()?.trim().to_string()).filter(|k| !k.is_empty()),
            "--worktree" => out.worktree = true,
            "--for" => match value()?.as_str() {
                "review" => out.review = true,
                other => return Err(format!("--for takes review, not {other}")),
            },
            "--same-title" => out.same_title = true,
            "--loop" => out.looped = true,
            "--turn" | "--cycles" | "--depth" | "--workers" => {
                let n: u64 = value()?
                    .parse()
                    .map_err(|_| format!("{arg} takes a number"))?;
                match arg.as_str() {
                    "--turn" => out.turn = Some(n),
                    "--cycles" => out.cycles = Some(n),
                    "--depth" => out.depth = Some(n),
                    _ => out.workers = Some(n),
                }
            }
            "--timeout" => {
                out.timeout = Some(
                    value()?
                        .parse()
                        .map_err(|_| "--timeout takes seconds".to_string())?,
                )
            }
            "--" => rest_is_text = true,
            "-h" | "--help" => return Err(USAGE.into()),
            _ if out.command.is_empty() => out.command = arg.clone(),
            flag if flag.starts_with("--") => return Err(format!("unknown option {flag}")),
            _ => out.words.push(arg.clone()),
        }
    }
    let n = out.words.len();
    let ok = match out.command.as_str() {
        "start" => n >= 1,
        "list" | "meter" | "limits" => n == 0,
        "task" => n <= 1,
        "wait" => n >= 1,
        // It has a line of its own, which `heavy` reads: CMD's options are not ours.
        "heavy" => false,
        "result" | "stop" => n == 1,
        "send" => n >= 2,
        "close" | "clean" => (n >= 1) != out.done,
        "" => return Err(USAGE.into()),
        other => return Err(format!("unknown command {other}\n{USAGE}")),
    };
    if !ok {
        return Err(format!("wrong arguments for {}\n{USAGE}", out.command));
    }
    Ok(out)
}

/// What `work start` keeps about a session it opened (one JSON file per
/// session on the server's machine): the task as given, so the session
/// can read it again after its context was compacted, and the key that
/// makes a second `start` of the same work go to it.
pub fn task_record(task: &str, key: Option<&str>, started_by: Option<&str>, now_ms: u64) -> Value {
    json!({ "task": task, "key": key, "started_by": started_by, "started_ms": now_ms })
}

/// File name of a session's task record: its pane id, made safe.
pub fn task_file_name(pane_id: &str) -> String {
    let safe: String = pane_id
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '_'
            }
        })
        .collect();
    format!("{safe}.json")
}

/// The live session already doing work `key`: among `agents`
/// (`deck.agent.list`), a connected one whose record (`key_of`) has it.
pub fn session_with_key<'a>(
    agents: &'a [Value],
    key: &str,
    key_of: impl Fn(&str) -> Option<String>,
) -> Option<&'a Value> {
    agents.iter().find(|a| {
        a.get("connected").and_then(Value::as_bool) == Some(true)
            && a.get("pane_id")
                .and_then(Value::as_str)
                .and_then(&key_of)
                .is_some_and(|k| k.eq_ignore_ascii_case(key))
    })
}

/// How a session is kept apart from the others that work in its
/// repository.
pub const SHARED: &str = "shared folder";
pub const WORKTREE: &str = "worktree";

/// A second `start` of a key must ask for the isolation the live session
/// of that key has: anything else is a mistake, and nothing is sent.
pub fn isolation_conflict(
    key: &str,
    id: &str,
    has_worktree: bool,
    wants_worktree: bool,
) -> Option<String> {
    if has_worktree == wants_worktree {
        return None;
    }
    let mode = |w: bool| if w { WORKTREE } else { SHARED };
    Some(format!(
        "key {key} is session {id}, which runs in mode `{}`; this start asks for mode `{}`. \
Nothing was sent or created. Start it the same way, or use another key.",
        mode(has_worktree),
        mode(wants_worktree)
    ))
}

fn slug(text: &str) -> String {
    let mut out = String::new();
    for c in text.chars() {
        if c.is_ascii_alphanumeric() {
            out.push(c.to_ascii_lowercase());
        } else if !out.ends_with('-') && !out.is_empty() {
            out.push('-');
        }
    }
    out.trim_end_matches('-').chars().take(40).collect()
}

/// The branch of an isolated worker: `work/<owner>/<key or seed>`, so two
/// owners never share one. `taken` says whether a name exists already; a
/// number is added until one is free.
pub fn worktree_branch(
    owner: Option<&str>,
    key: Option<&str>,
    seed: u64,
    taken: impl Fn(&str) -> bool,
) -> String {
    let owner = owner
        .map(slug)
        .filter(|o| !o.is_empty())
        .unwrap_or_else(|| "user".into());
    let name = key
        .map(slug)
        .filter(|k| !k.is_empty())
        .unwrap_or_else(|| format!("{:x}", seed % 0xff_ffff));
    let base = format!("work/{owner}/{name}");
    if !taken(&base) {
        return base;
    }
    (2u32..)
        .map(|n| format!("{base}-{n}"))
        .find(|b| !taken(b))
        .expect("some number is free")
}

/// What `work task` prints: the task, then where an isolated session works.
pub fn task_text(v: &Value) -> String {
    let mut text = v["task"].as_str().unwrap_or("").to_string();
    if let Some(w) = v.get("worktree").filter(|w| w.is_object()) {
        text.push_str(&format!(
            "\n\n[worktree {}  branch {}  base {}]",
            w["path"].as_str().unwrap_or("?"),
            w["branch"].as_str().unwrap_or("?"),
            w["base"].as_str().unwrap_or("?"),
        ));
    }
    text
}

pub fn limits_text(v: &Value) -> String {
    format!(
        "cycles   {}  automatic rounds in a row between a session and one worker, without the user\n\
depth    {}  how deep workers may start workers (a session nobody started is 0)\n\
workers  {}\n{}",
        v["cycles"], v["depth"],
        match v["workers"].as_u64() {
            Some(n) => format!("{n}  workers that work at the same time on this server"),
            None => "-  no number set: only an overloaded node starts no more of them".into(),
        },
        v["file"].as_str().unwrap_or("")
    )
}

/// A session's state as `work` reports it.
pub fn state_of(agent: &Value) -> &'static str {
    if agent.get("connected").and_then(Value::as_bool) != Some(true) {
        return "exited";
    }
    match agent.get("status").and_then(Value::as_str) {
        Some("working") => "working",
        Some("blocked") => "blocked: needs the user",
        // Its turn is over, its built-in subagents are not.
        _ if agent.get("helpers").and_then(Value::as_u64).unwrap_or(0) > 0 => "working",
        _ => "idle",
    }
}

pub fn ago(ms: u64, now: u64) -> String {
    if ms == 0 {
        return "-".into();
    }
    let s = now.saturating_sub(ms) / 1000;
    match s {
        0..=59 => format!("{s}s ago"),
        60..=3599 => format!("{}m ago", s / 60),
        _ => format!("{}h ago", s / 3600),
    }
}

/// Same folder, whatever the slashes or (on Windows) the case.
pub fn same_dir(a: &str, b: &str) -> bool {
    let norm = |p: &str| {
        let p = p.replace('\\', "/").trim_end_matches('/').to_string();
        if cfg!(windows) {
            p.to_lowercase()
        } else {
            p
        }
    };
    norm(a) == norm(b)
}

/// Why an agent must name its worker (again), if it must: the user tells
/// the tasks apart by these names in the agent's chat. `open`: the names of
/// its open workers.
pub fn title_problem(title: Option<&str>, open: &[String], same_ok: bool) -> Option<String> {
    let rule = "1-3 words that say what this task is about, in the language of the user's \
request, e.g. --title \"Leave calendar\"";
    let Some(title) = title.map(str::trim).filter(|t| !t.is_empty()) else {
        return Some(format!(
            "not started: name the task with --title ({rule}). Nothing was opened."
        ));
    };
    let words = title
        .split_whitespace()
        .filter(|w| w.chars().any(char::is_alphanumeric))
        .count();
    if words == 0 || words > 3 || title.chars().count() > 48 {
        return Some(format!(
            "not started: --title \"{title}\" is not {rule}. Nothing was opened."
        ));
    }
    let same = open
        .iter()
        .any(|o| o.trim().to_lowercase() == title.to_lowercase());
    (same && !same_ok).then(|| {
        format!(
            "not started: another open session of yours is called \"{title}\". Name this one by what \
sets it apart in the request (\"Tests Linux\", \"Tests Windows\"); no numbers, nothing made up. \
If the request says nothing that sets it apart, repeat with --same-title. Nothing was opened."
        )
    })
}

/// Why an agent may not simply hand `task` to a session: a `/loop` makes a
/// chat that wakes itself, which ends with that chat, and after a week. Right
/// only for a bot the user wants to talk with (`--loop`).
pub fn loop_problem(task: &str, meant: bool) -> Option<String> {
    (!meant && task.split_whitespace().next() == Some("/loop")).then(|| {
        "not handed on: a /loop ends with its chat, and after 7 days. \
Something watched or repeated is a construct: give the worker the wish itself (what to watch, what to do, \
how often) and tell it to begin with `deck-server construct help`. A construct can use a Skill, tools and claude.ai \
connectors (Slack, Gmail) too. Only when the user asks for a chat, repeat this with --loop: they see that chat among the bots too"
            .to_string()
    })
}

/// A short tab label from the task.
pub fn title_of(task: &str) -> String {
    let line = task
        .lines()
        .find(|l| !l.trim().is_empty())
        .unwrap_or("work");
    let t: String = line.trim().chars().take(40).collect();
    if line.trim().chars().count() > 40 {
        format!("{t}…")
    } else {
        t
    }
}

pub fn list_text(v: &Value, now: u64) -> String {
    let rows = v["sessions"].as_array().cloned().unwrap_or_default();
    if rows.is_empty() {
        return "no sessions".into();
    }
    rows.iter()
        .map(|s| {
            format!(
                "{}  {}  {}  {}{}",
                s["id"].as_str().unwrap_or(""),
                s["state"].as_str().unwrap_or(""),
                ago(s["last_activity_ms"].as_u64().unwrap_or(0), now),
                s["key"]
                    .as_str()
                    .map(|k| format!("[{k}] "))
                    .unwrap_or_default(),
                s["title"].as_str().unwrap_or("")
            )
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// Is `wait` over? With `any` as soon as one of them does not work, else when
/// none does.
pub fn wait_over(states: &[&str], any: bool) -> bool {
    let working = states.iter().filter(|s| **s == "working").count();
    if any {
        working < states.len()
    } else {
        working == 0
    }
}

/// `work heavy [--what NAME] -- CMD ARGS...`: the name and the command. The
/// `--` may be missing when CMD follows at once.
pub fn heavy_args(args: &[String]) -> Result<(Option<String>, Vec<String>), String> {
    let (mut what, mut at) = (None, 0);
    while let Some(arg) = args.get(at) {
        match arg.as_str() {
            "--what" => {
                what = Some(args.get(at + 1).ok_or("--what needs a value")?.clone());
                at += 2;
            }
            "--" => {
                at += 1;
                break;
            }
            a if a.starts_with("--") => {
                return Err(format!("unknown option {a}: CMD comes after --"))
            }
            _ => break,
        }
    }
    let cmd = args.get(at..).unwrap_or_default().to_vec();
    if cmd.is_empty() {
        return Err("no command: deck-server work heavy [--what NAME] -- CMD ARGS...".into());
    }
    Ok((what, cmd))
}

/// Exit code of `wait` for the states it ended with.
pub fn wait_code(states: &[&str], timed_out: bool) -> i32 {
    if timed_out {
        2
    } else if states.iter().any(|s| s.starts_with("blocked")) {
        3
    } else {
        0
    }
}

pub fn pct_text(u: &Value, window: &str) -> String {
    match u.pointer(&format!("/{window}/pct")).and_then(Value::as_f64) {
        Some(p) => {
            let reset = u
                .pointer(&format!("/{window}/countdown"))
                .and_then(Value::as_str)
                .map(|c| format!(" (resets in {c})"))
                .unwrap_or_default();
            format!("{p:.0}%{reset}")
        }
        None => "?".into(),
    }
}

pub fn meter_text(v: &Value) -> String {
    let mut out = vec![format!(
        "accounts (auto-switch {}):",
        if v["auto_switch"].as_bool() == Some(true) {
            "on"
        } else {
            "off"
        }
    )];
    for a in v["accounts"].as_array().into_iter().flatten() {
        let u = json!({ "fiveHour": a["five_hour"], "sevenDay": a["seven_day"] });
        out.push(format!(
            "{} {}  5h {}  7d {}{}{}",
            if a["active"].as_bool() == Some(true) {
                "*"
            } else {
                " "
            },
            a["email"].as_str().unwrap_or(""),
            pct_text(&u, "fiveHour"),
            pct_text(&u, "sevenDay"),
            if a["auto_switch"].as_bool() == Some(false) {
                "  [not in auto-switch]"
            } else {
                ""
            },
            match a["status"].as_str() {
                Some("ok") | None => String::new(),
                Some(s) => format!("  [{s}]"),
            },
        ));
    }
    match v["context"].get("context_used").and_then(Value::as_u64) {
        Some(used) => {
            let window = v["context"]["context_window"]
                .as_u64()
                .unwrap_or(200_000)
                .max(1);
            out.push(format!(
                "your context: {}k / {}k ({}%)",
                used / 1000,
                window / 1000,
                used * 100 / window
            ));
        }
        None => out.push("your context: not known yet".into()),
    }
    out.join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_worker_is_named_in_one_to_three_words() {
        let none: [String; 0] = [];
        assert!(title_problem(None, &none, false)
            .unwrap()
            .contains("--title"));
        assert!(title_problem(Some("  "), &none, false).is_some());
        assert!(title_problem(Some("Fix the login page now"), &none, false).is_some());
        assert_eq!(
            title_problem(Some("Календарь отпусков"), &none, false),
            None
        );
        assert_eq!(title_problem(Some("CI"), &none, false), None);
        let open = ["Экспорт".to_string()];
        assert!(title_problem(Some("экспорт"), &open, false)
            .unwrap()
            .contains("--same-title"));
        assert_eq!(title_problem(Some("экспорт"), &open, true), None);
        assert_eq!(title_problem(Some("Экспорт Второй"), &open, false), None);
    }

    #[test]
    fn a_loop_is_not_handed_on() {
        assert!(loop_problem("/loop 5m /review", false).is_some());
        assert!(loop_problem("  /loop", false).is_some());
        assert_eq!(loop_problem("/loop 5m /review", true), None);
        assert_eq!(loop_problem("Explain what /loop does", false), None);
        assert_eq!(loop_problem("/loops", false), None);
        assert_eq!(loop_problem("", false), None);
    }

    #[test]
    fn key_and_task() {
        let a = parse(&args(&["start", "--key", "NR-12", "fix", "it"])).unwrap();
        assert_eq!((a.key.as_deref(), a.words.len()), (Some("NR-12"), 2));
        assert_eq!(
            parse(&args(&["start", "--key", " ", "x"])).unwrap().key,
            None
        );
        assert!(parse(&args(&["task"])).is_ok());
        assert_eq!(
            parse(&args(&["task", "w1:p2"])).unwrap().words,
            vec!["w1:p2"]
        );
        assert!(parse(&args(&["task", "a", "b"])).is_err());
        assert_eq!(task_file_name("w1:p2/x"), "w1_p2_x.json");
        let r = task_record("do x", Some("K"), None, 5);
        assert_eq!(
            (
                r["task"].as_str(),
                r["key"].as_str(),
                r["started_ms"].as_u64()
            ),
            (Some("do x"), Some("K"), Some(5))
        );
        let agents = vec![
            json!({"pane_id":"p1","connected":true}),
            json!({"pane_id":"p2","connected":false}),
            json!({"pane_id":"p3","connected":true}),
        ];
        let keys = |p: &str| match p {
            "p1" => None,
            "p2" | "p3" => Some("nr-12".to_string()),
            _ => None,
        };
        let found = session_with_key(&agents, "NR-12", keys).unwrap();
        assert_eq!(found["pane_id"], "p3", "a gone session does not count");
        assert!(session_with_key(&agents, "other", keys).is_none());
        let list = json!({"sessions":[{"id":"p3","state":"idle","last_activity_ms":0,"key":"NR-12","title":"fix"}]});
        assert_eq!(list_text(&list, 0), "p3  idle  -  [NR-12] fix");
    }

    fn args(list: &[&str]) -> Vec<String> {
        list.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn a_session_can_be_started_for_a_review() {
        let start = |what: &str| parse(&args(&["start", "--for", what, "look", "at", "it"]));
        assert!(start("review").unwrap().review);
        assert!(start("fun").is_err());
        assert!(!parse(&args(&["start", "x"])).unwrap().review);
    }

    #[test]
    fn parses_commands_and_options() {
        let a = parse(&args(&[
            "start", "--cwd", "/r", "--title", "T", "--model", "opus", "fix", "it",
        ]))
        .unwrap();
        assert_eq!(
            (
                a.command.as_str(),
                a.cwd.as_deref(),
                a.title.as_deref(),
                a.model.as_deref()
            ),
            ("start", Some("/r"), Some("T"), Some("opus"))
        );
        assert_eq!(a.words, ["fix", "it"]);
        let a = parse(&args(&["wait", "p1", "p2", "--timeout", "30", "--json"])).unwrap();
        assert_eq!((a.words.len(), a.timeout, a.json), (2, Some(30), true));
        let a = parse(&args(&["send", "p1", "--", "--not-a-flag", "x"])).unwrap();
        assert_eq!(a.words, ["p1", "--not-a-flag", "x"]);
        assert!(parse(&args(&["list", "--all"])).unwrap().all);
        for bad in [
            &[][..],
            &["nope"],
            &["start"],
            &["result"],
            &["send", "p1"],
            &["wait", "--timeout", "x", "p"],
            &["list", "--bad"],
            &["close"],
            &["close", "--done", "p1"],
        ] {
            assert!(parse(&args(bad)).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn parses_isolation_turn_and_limits() {
        let a = parse(&args(&["start", "--worktree", "--key", "ui", "do", "it"])).unwrap();
        assert!(a.worktree && a.key.as_deref() == Some("ui"));
        let a = parse(&args(&["result", "w1:p2", "--turn", "3"])).unwrap();
        assert_eq!(a.turn, Some(3));
        assert!(parse(&args(&["result", "w1:p2", "--turn", "x"])).is_err());
        let a = parse(&args(&["limits", "--cycles", "5", "--workers", "2"])).unwrap();
        assert_eq!((a.cycles, a.depth, a.workers), (Some(5), None, Some(2)));
        assert!(parse(&args(&["clean", "--done"])).unwrap().done);
        assert!(parse(&args(&["clean"])).is_err());
    }

    #[test]
    fn a_key_in_another_isolation_mode_is_an_error_that_names_both() {
        assert!(isolation_conflict("ui", "w1:p2", true, true).is_none());
        assert!(isolation_conflict("ui", "w1:p2", false, false).is_none());
        let e = isolation_conflict("ui", "w1:p2", false, true).unwrap();
        assert!(
            e.contains("`shared folder`")
                && e.contains("`worktree`")
                && e.contains("Nothing was sent")
        );
        let e = isolation_conflict("ui", "w1:p2", true, false).unwrap();
        assert!(e.find("`worktree`").unwrap() < e.find("`shared folder`").unwrap());
    }

    #[test]
    fn worktree_branches_differ_between_owners_and_never_collide() {
        let free = |_: &str| false;
        assert_eq!(
            worktree_branch(Some("w1:p1"), Some("Fix UI!"), 0, free),
            "work/w1-p1/fix-ui"
        );
        assert_eq!(
            worktree_branch(Some("w2:p1"), Some("Fix UI!"), 0, free),
            "work/w2-p1/fix-ui"
        );
        assert_eq!(worktree_branch(None, None, 0xabc, free), "work/user/abc");
        let taken = |b: &str| b == "work/w1-p1/fix-ui" || b == "work/w1-p1/fix-ui-2";
        assert_eq!(
            worktree_branch(Some("w1:p1"), Some("fix ui"), 0, taken),
            "work/w1-p1/fix-ui-3"
        );
    }

    #[test]
    fn task_text_shows_the_worktree() {
        let plain = json!({"task": "do it"});
        assert_eq!(task_text(&plain), "do it");
        let iso = json!({"task": "do it", "worktree": {"path": "/wt/x", "branch": "work/a/b", "base": "abc123"}});
        let t = task_text(&iso);
        assert!(
            t.starts_with("do it\n")
                && t.contains("/wt/x")
                && t.contains("work/a/b")
                && t.contains("abc123")
        );
    }

    #[test]
    fn parses_close() {
        let a = parse(&args(&["close", "p1", "p2"])).unwrap();
        assert_eq!(
            (a.command.as_str(), a.words.len(), a.done),
            ("close", 2, false)
        );
        assert!(parse(&args(&["close", "--done"])).unwrap().done);
    }

    #[test]
    fn states_and_wait_codes() {
        assert_eq!(
            state_of(&json!({"connected": true, "status": "working"})),
            "working"
        );
        assert_eq!(
            state_of(&json!({"connected": true, "status": "blocked"})),
            "blocked: needs the user"
        );
        assert_eq!(
            state_of(&json!({"connected": true, "status": "idle"})),
            "idle"
        );
        assert_eq!(
            state_of(&json!({"connected": false, "status": "working"})),
            "exited"
        );
        assert_eq!(wait_code(&["idle", "exited"], false), 0);
        assert_eq!(wait_code(&["idle", "blocked: needs the user"], false), 3);
        assert_eq!(wait_code(&["working"], true), 2);
        // `--any` ends with the first that ends, else with the last.
        assert!(wait_over(&["working", "idle"], true) && !wait_over(&["working", "idle"], false));
        assert!(!wait_over(&["working", "working"], true) && wait_over(&["idle"], false));
        assert!(parse(&args(&["wait", "--any", "p1", "p2"])).unwrap().any);
    }

    #[test]
    fn a_heavy_command_keeps_its_own_options() {
        let of = |a: &[&str]| heavy_args(&args(a));
        let (what, cmd) = of(&["--what", "tests", "--", "cargo", "test", "--", "--all"]).unwrap();
        assert_eq!(
            (what.as_deref(), cmd),
            (Some("tests"), args(&["cargo", "test", "--", "--all"]))
        );
        assert_eq!(of(&["make", "--all"]).unwrap().1, args(&["make", "--all"]));
        assert!(
            of(&["--"]).is_err() && of(&["--json", "make"]).is_err() && of(&["--what"]).is_err()
        );
    }

    #[test]
    fn titles_folders_and_times() {
        assert_eq!(title_of("\n  fix the parser\nthen more"), "fix the parser");
        assert_eq!(title_of(&"x".repeat(50)).chars().count(), 41);
        assert!(same_dir("C:\\Work\\repo\\", "C:/Work/repo"));
        assert_eq!(ago(0, 10_000), "-");
        assert_eq!(ago(5_000, 10_000), "5s ago");
        assert_eq!(ago(1, 7_200_001), "2h ago");
    }

    #[test]
    fn meter_text_shows_accounts_and_context() {
        let v = json!({
            "auto_switch": true,
            "accounts": [
                {"email": "a@x", "active": true, "status": "ok", "auto_switch": true,
                 "five_hour": {"pct": 42.0, "countdown": "2h 10m"}, "seven_day": {"pct": 13.0}},
                {"email": "b@x", "active": false, "status": "relogin", "auto_switch": false,
                 "five_hour": null, "seven_day": null},
            ],
            "context": {"context_used": 50_000, "context_window": 200_000},
        });
        let t = meter_text(&v);
        assert!(t.contains("auto-switch on"));
        assert!(t.contains("* a@x  5h 42% (resets in 2h 10m)  7d 13%"));
        assert!(t.contains("b@x  5h ?  7d ?  [not in auto-switch]  [relogin]"));
        assert!(t.contains("your context: 50k / 200k (25%)"));
    }

    #[test]
    fn list_text_rows() {
        let v = json!({"sessions": [{"id": "p1", "state": "idle", "last_activity_ms": 1_000, "title": "fix"}]});
        assert_eq!(list_text(&v, 3_000), "p1  idle  2s ago  fix");
        assert_eq!(list_text(&json!({"sessions": []}), 0), "no sessions");
    }
}
