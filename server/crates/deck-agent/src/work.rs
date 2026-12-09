//! The pure part of `deck-server work` (ADR 0007): its command line, the
//! states it reports and its text output. The server binary does the
//! requests (`server/src/deck_server/work.rs`).

use serde_json::{json, Value};

pub const USAGE: &str = "usage: deck-server work <command> [--json]
  start [--cwd DIR] [--title T] [--model M] TASK|-   open a session, TASK as its first message
  list [--all]                                      the sessions you started (--all: every one)
  wait ID... [--timeout S]                          until none is working (exit 0 idle, 2 timeout, 3 needs the user)
  result ID                                         its last reply
  send ID TEXT                                      another message to it
  stop ID                                           interrupt its turn
  meter                                             accounts, their use, your context";

#[derive(Debug, Default, PartialEq)]
pub struct Args {
    pub command: String,
    pub json: bool,
    pub all: bool,
    pub cwd: Option<String>,
    pub title: Option<String>,
    pub model: Option<String>,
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
            "--cwd" => out.cwd = Some(value()?),
            "--title" => out.title = Some(value()?),
            "--model" => out.model = Some(value()?),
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
        "list" | "meter" => n == 0,
        "wait" => n >= 1,
        "result" | "stop" => n == 1,
        "send" => n >= 2,
        "" => return Err(USAGE.into()),
        other => return Err(format!("unknown command {other}\n{USAGE}")),
    };
    if !ok {
        return Err(format!("wrong arguments for {}\n{USAGE}", out.command));
    }
    Ok(out)
}

/// A session's state as `work` reports it.
pub fn state_of(agent: &Value) -> &'static str {
    if agent.get("connected").and_then(Value::as_bool) != Some(true) {
        return "exited";
    }
    match agent.get("status").and_then(Value::as_str) {
        Some("working") => "working",
        Some("blocked") => "blocked: needs the user",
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
                "{}  {}  {}  {}",
                s["id"].as_str().unwrap_or(""),
                s["state"].as_str().unwrap_or(""),
                ago(s["last_activity_ms"].as_u64().unwrap_or(0), now),
                s["title"].as_str().unwrap_or("")
            )
        })
        .collect::<Vec<_>>()
        .join("\n")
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

    fn args(list: &[&str]) -> Vec<String> {
        list.iter().map(|s| s.to_string()).collect()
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
        ] {
            assert!(parse(&args(bad)).is_err(), "{bad:?}");
        }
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
