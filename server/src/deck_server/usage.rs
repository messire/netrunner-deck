//! `deck-server usage [--days N] [--by WHAT] [--task ID] [--json]`: what
//! Claude spent on this node in the last N days (7), as the running server
//! knows it (ADR 0019); with `--task`, on that task alone (its id is in
//! `--by task --json`): so two ways to do the same work are compared. WHAT: identity, provider, model, consumer, source, stage
//! (the default), mark, task, session or agent.

use deck_usage::wire::{Attribution, By, Cell, Coverage, Detail, Report, Share, Slice, HEADER};
use deck_usage::{DAY_MS, QUARTER_MS};
use serde_json::{json, Value};

const USAGE: &str = "usage: deck-server usage [--days N] [--by identity|provider|model|consumer|source|stage|mark|task|session|agent] [--task ID] [--json]";

struct Args {
    days: u64,
    by: String,
    task: Option<String>,
    json: bool,
}

fn parse(args: &[String]) -> Result<Args, String> {
    let mut out = Args {
        days: 7,
        by: "stage".into(),
        task: None,
        json: false,
    };
    let mut it = args.iter();
    while let Some(arg) = it.next() {
        let mut value = || it.next().ok_or_else(|| format!("{arg} needs a value"));
        match arg.as_str() {
            "--json" => out.json = true,
            "--by" => out.by = value()?.clone(),
            "--task" => out.task = Some(value()?.clone()),
            "--days" => {
                let days = value()?.parse().ok().filter(|n| (1..=400).contains(n));
                out.days = days.ok_or("--days takes a number up to 400")?;
            }
            _ => return Err(USAGE.into()),
        }
    }
    Ok(out)
}

fn ask(method: &str, params: Value) -> Result<Value, String> {
    let line = json!({ "id": "deck-usage", "method": method, "params": params }).to_string();
    let reply = crate::send_line(&line).ok_or("deck-server is not running")?;
    let mut reply: Value = serde_json::from_str(&reply).map_err(|e| format!("bad reply: {e}"))?;
    match reply["error"]["message"].as_str() {
        Some(why) => Err(why.to_string()),
        None => Ok(reply["result"].take()),
    }
}

fn f(cell: &Cell, name: &str) -> Option<u64> {
    HEADER.iter().position(|h| *h == name).and_then(|i| cell[i])
}

/// `~`: some of it is not known.
fn figure(cell: &Cell, name: &str, usd: bool) -> String {
    let Some(n) = f(cell, name) else {
        return "?".into();
    };
    let part = if f(cell, &format!("no_{name}")).unwrap_or(0) > 0 {
        "~"
    } else {
        ""
    };
    if usd {
        format!("{part}{:.2}", n as f64 / 1e6)
    } else {
        format!("{part}{n}")
    }
}

fn row(name: &str, cell: &Cell) -> String {
    let name: String = name.chars().take(40).collect();
    let more = if f(cell, "more").unwrap_or(0) > 0 {
        ">"
    } else {
        ""
    };
    format!(
        "{name:<40} {:>8} {:>12} {:>10} {:>14} {:>12} {:>9}\n",
        format!("{more}{}", figure(cell, "calls", false)),
        figure(cell, "in", false),
        figure(cell, "out", false),
        figure(cell, "cr", false),
        figure(cell, "cw", false),
        figure(cell, "est", true),
    )
}

fn head(by: &str) -> String {
    format!(
        "{by:<40} {:>8} {:>12} {:>10} {:>14} {:>12} {:>9}\n",
        "calls", "input", "output", "cache read", "cache write", "est. USD"
    )
}

fn covered(c: &Coverage) -> String {
    let mut out = Vec::new();
    if c.importing {
        out.push("old conversations are still being read".to_string());
    }
    for (n, what) in [
        (c.behind, "files not read to their end yet"),
        (c.no_total, "processes ended without a total"),
        (c.incomplete, "calls with a figure missing or guessed"),
        (c.unlisted.requests, "requests without an answer"),
        (c.foreign, "calls made on another node"),
        (c.bad_lines, "lines that could not be read"),
        (
            c.undecided,
            "conversations that may not be Deck's, not counted",
        ),
    ] {
        if n > 0 {
            out.push(format!("{n} {what}"));
        }
    }
    if let Some(a) = &c.attribution {
        let u = &a.unknown;
        for (part, why) in [
            (u.before, "from before notes were kept"),
            (u.unseen, "without a note of who ran them"),
            (u.message, "begun by no message from Deck"),
            (u.chain, "by messages whose task nobody can tell"),
            (u.agent, "by subagents of an unknown kind"),
            (u.service, "of no task, made by the server itself"),
            (u.rest, "not listed by call"),
        ] {
            if part.calls + part.tokens > 0 {
                let Share { calls, tokens } = part;
                out.push(format!("unknown: {calls} calls, {tokens} tokens {why}"));
            }
        }
    }
    out.iter().map(|l| format!("  {l}\n")).collect()
}

/// Of a total, how much has a consumer, a task and a stage.
fn known(total: &Cell, a: &Attribution) -> String {
    let all = ["in", "out", "cr", "cw"].map(|n| f(total, n).unwrap_or(0));
    let all = Share {
        calls: f(total, "calls").unwrap_or(0),
        tokens: all.iter().sum(),
    };
    // Rounded down: 100% is all of it.
    let percent = |part: u64, of: u64| match of {
        0 => "?".to_string(),
        of => format!("{}%", part * 100 / of),
    };
    let one = |name: &str, s: Share| {
        let (calls, tokens) = (percent(s.calls, all.calls), percent(s.tokens, all.tokens));
        format!("{name} {calls} / {tokens}")
    };
    let (c, t, s) = (a.consumer, a.task, a.stage);
    let all = [one("consumer", c), one("task", t), one("stage", s)].join(", ");
    format!("  known, by calls / tokens: {all}\n")
}

fn text(by: &str, r: &Report, rows: Vec<(String, Cell)>) -> String {
    let mut out = head(by);
    for (name, cell) in rows {
        out += &row(&name, &cell);
    }
    out += &row("total", &r.total);
    if let Some(rest) = &r.coverage.rest {
        out += &row("  of it not listed by call", rest);
    }
    for (name, beside) in [
        ("not in it: old conversations' gap", &r.coverage.history_gap),
        ("not in it: not proven", &r.coverage.unsettled),
    ] {
        if let Some(cell) = beside {
            out += &row(name, cell);
        }
    }
    if let Some(a) = &r.coverage.attribution {
        out += &known(&r.total, a);
    }
    out + &covered(&r.coverage)
}

/// Two bots can have one name: the end of the id tells them apart.
fn label(key: &str, name: Option<&str>) -> String {
    let (Some(name), Some(bot)) = (name, key.strip_prefix("construct/")) else {
        return name.unwrap_or(key).to_string();
    };
    let name: String = name.chars().take(31).collect();
    let end = bot.char_indices().rev().nth(5).map_or(0, |(i, _)| i);
    format!("{name} ({})", &bot[end..])
}

fn rows_of(slice: &Slice) -> Vec<(String, Cell)> {
    let rows = slice
        .rows
        .iter()
        .map(|g| (label(&g.key, g.name.as_deref()), g.cell));
    let other = slice.other.iter();
    rows.chain(other.map(|o| (format!("{} others", o.groups), o.cell)))
        .collect()
}

fn go(args: &[String]) -> Result<String, String> {
    let a = parse(args)?;
    let now = crate::api::machine::now_ms();
    let to = now.div_ceil(QUARTER_MS) * QUARTER_MS;
    let from = to - a.days * DAY_MS;
    let report = ask("deck.usage.report", json!({ "edges": [from, to] }))?;
    let bad = |e: serde_json::Error| format!("bad reply: {e}");
    let r: Report = serde_json::from_value(report.clone()).map_err(bad)?;
    let g = &r.groups;
    let slice = match a.by.as_str() {
        // (Of one task there are only details.)
        _ if a.task.is_some() => None,
        "identity" => Some(&g.identities),
        "provider" => Some(&g.providers),
        "model" => Some(&g.models),
        "consumer" => Some(&g.consumers),
        "source" => Some(&g.sources),
        "stage" => Some(&g.stages),
        "mark" => Some(&g.marks),
        _ => None,
    };
    if let Some(slice) = slice {
        return Ok(match a.json {
            true => report.to_string(),
            false => text(&a.by, &r, rows_of(slice)),
        });
    }
    let by: By = serde_json::from_value(json!(a.by)).map_err(|_| USAGE.to_string())?;
    let detail = ask(
        "deck.usage.detail",
        json!({ "from": from, "to": to, "by": by, "limit": 50, "where": { "task": a.task } }),
    )?;
    if a.json {
        return Ok(json!({ "report": report, "detail": detail }).to_string());
    }
    let d: Detail = serde_json::from_value(detail).map_err(bad)?;
    if a.task.is_some() {
        let rows = d.rows.iter();
        let rows = rows.map(|r| row(r.title.as_ref().unwrap_or(&r.key), &r.cell));
        return Ok(rows.fold(head(&a.by), |out, r| out + &r));
    }
    let rows = d.rows.into_iter();
    let rows = rows.map(|r| (r.title.unwrap_or(r.key), r.cell)).collect();
    Ok(text(&a.by, &r, rows))
}

pub(crate) fn run(args: &[String]) -> i32 {
    match go(args) {
        Ok(text) => {
            println!("{}", text.trim_end());
            0
        }
        Err(why) => {
            eprintln!("{why}");
            1
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_is_missing_shows() {
        let mut cell: Cell = [Some(0); HEADER.len()];
        let mut set = |name: &str, v| cell[HEADER.iter().position(|h| *h == name).unwrap()] = v;
        set("calls", Some(3));
        set("in", None);
        set("out", Some(70));
        set("no_out", Some(1));
        set("est", Some(1_234_567));
        let line = row("review", &cell);
        let words: Vec<&str> = line.split_whitespace().collect();
        assert_eq!(words, ["review", "3", "?", "~70", "0", "0", "1.23"]);
    }

    #[test]
    fn a_bot_goes_by_its_name_and_the_end_of_its_id() {
        let of = |name| label("construct/bot-0a1b2c3d", name);
        assert_eq!(of(Some("Demo reviewer")), "Demo reviewer (1b2c3d)");
        assert_eq!(of(None), "construct/bot-0a1b2c3d");
        assert!(of(Some(&"й".repeat(50))).ends_with("й (1b2c3d)"));
        assert_eq!(label("construct/ab", Some("Demo")), "Demo (ab)");
        assert_eq!(label("claude/1", Some("a login")), "a login");
    }

    #[test]
    fn how_much_is_known_is_rounded_down() {
        let mut total: Cell = [Some(0); HEADER.len()];
        for (name, n) in [("in", 100), ("cr", 900), ("calls", 4)] {
            total[HEADER.iter().position(|h| *h == name).unwrap()] = Some(n);
        }
        let share = |calls, tokens| Share { calls, tokens };
        let a = Attribution {
            consumer: share(4, 1000),
            task: share(3, 999),
            stage: share(0, 5),
            unknown: Default::default(),
        };
        let is =
            "  known, by calls / tokens: consumer 100% / 100%, task 75% / 99%, stage 0% / 0%\n";
        assert_eq!(known(&total, &a), is);
    }

    #[test]
    fn arguments() {
        let args = |s: &str| s.split_whitespace().map(str::to_string).collect::<Vec<_>>();
        let a = parse(&args("--days 30 --by model --task t1 --json")).unwrap();
        assert_eq!((a.days, a.by.as_str(), a.json), (30, "model", true));
        assert_eq!(a.task.as_deref(), Some("t1"));
        assert!(parse(&args("--days 0")).is_err());
        assert!(parse(&args("--what")).is_err());
    }
}
