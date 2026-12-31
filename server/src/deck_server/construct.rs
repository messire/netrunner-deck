//! `deck-server construct ...`: an agent's means to make and run bots
//! (ADR 0013), on the server of its own pane or, through Deck, on another
//! node. Prints JSON: agents read it. The user's own yes (`approve`) is not
//! here: it is given on the bot's card in Deck.

use std::io::Read;
use std::path::Path;
use std::time::{Duration, Instant};

use serde_json::{json, Value};

const USAGE: &str = "usage: deck-server construct <command> [--node NAME]
  help                          what a bot is made of: bot.json, the programs' input and output, examples
  nodes [DIR]                   every node Deck knows, what it can run, why not, and which one to take
                                (DIR: for the bot in it, and which nodes have the same or a similar one already);
                                --prefer A,B: keep this order of the user's
  list                          the bots of this one node (--node NAME: of that one)
  show ID | history ID | files ID [--version N]
  diff ID [--from N] [--version N]
                                what differs in files and bot.json; alone: from the running version to the newest
  check DIR                     is the bot in DIR (bot.json + its files) valid, can the node run it, and which
                                bots of that node do some of the same (`similar`)?
  create DIR [--request KEY]    keep it there, stopped. The same again, or the same KEY: the same bot
  update ID DIR                 a new version from DIR, not running yet
  set ID FIELD=JSON...          change fields of its bot.json only, e.g. 'trigger={\"kind\":\"interval\",\"every_s\":300}'
  trial ID [--version N] [--event FILE] [--apply]
                                try the newest version without writing anything; waits for the end
                                (--event: on this event; --apply: it runs from then on if it passed)
  advise ID                     what could make it cheaper: a draft that takes away what its sessions never used, on what that
                                rests, what could go wrong and what nobody knows. No model is asked and nothing is applied
  compare ID [--spec FILE] [--examples FILE]
                                only the plan of trying that draft (or FILE) beside the bot as it is: the calls, what is left
                                today, why it cannot be done. The user starts and applies it, on the bot's card.
                                FILE of examples: [{\"event\": {..}, \"expect\": [\"text\" or \"[skip]\"], \"answers\": {SERVER: {TOOL: ..}}}]
  start | pause | stop | retry ID
  use ID --version N            go (back) to a version that passed its trial
  resolve ID KEY written|not-written
                                an event whose write is unknown: only after someone looked at the target
  drop ID KEY                   give up an event
  event ID FILE                 hand it an event
  tasks ID                      the tasks of a bot with a queue: state, attempts, what they wait for
  task ID KEY pause | resume | cancel | priority N
                                one of them; a pause holds until resume, priority is 0 to 9 (9 first)
  move ID --to NAME             to another node; it goes on there where it stopped
  delete ID [--confirm]         without --confirm: only what would be lost
  archive [WORDS...] [--before MS]
                                the bots that ended, and how; show, history and files work for them too
  restore ID                    bring one back: stopped, to be tried and started again
  ledger [WORDS...] [--bot ID] [--task KEY] [--kind KIND] [--from MS] [--to MS] [--before SEQ] [--limit N]
                                what bots did and why, the newest first
  ledger [WORDS...] [--bot ID] [--task KEY] [--run RUN] [--kind KIND,...] [--thread T] [--artifact A]
         [--from MS] [--to MS] [--before SEQ] [--limit N]
                                what bots did and why, the newest first; --bots: every bot it knows, also those gone
  context [ID] [--task KEY]     what is known of a bot or one of its tasks: goal, facts, attempts, results, next step.
                                Without ID, in a bot's run: of that run. The bot need not be there any more
  postmortem ID                 Claude looks back on what went wrong and what to do otherwise; waits for it
  backup list | now             the copies of all bots and the ledger; make one
  backup verify [NAME]          can it be read back, and is it like what is here?
  backup restore NAME [--bot ID] [--confirm]
                                bring back what is missing or broken here, stopped; without --confirm: only what it would do.
                                backup also works while no server runs; --from FOLDER: the copies of another node
  note KIND TEXT [--way W --conditions C] [--data JSON] [--thread T] [--artifact A] [--action A]
                                in a bot's run: write it down there; KIND: fact, hypothesis, attempt (needs --way
                                and --conditions), decision, result, next
  note hold H-N [--advice A] [--consequence C] [--thread T]
                                in a bot's run: what you advise the user about what is held, and what waits meanwhile
  migration                     what became of the bots of before when this server learned more: before, after, why
  holds [--bot ID]              what waits for the user (only the user answers, in Deck)";

#[derive(Default)]
struct Args {
    words: Vec<String>,
    node: Option<String>,
    to: Option<String>,
    from: Option<String>,
    bots: bool,
    request: Option<String>,
    prefer: Option<String>,
    event: Option<String>,
    spec: Option<String>,
    examples: Option<String>,
    version: Option<u64>,
    apply: bool,
    confirm: bool,
    /// What `ledger` and `note` hand on as it is, by the name of the parameter.
    more: serde_json::Map<String, Value>,
}

fn number(name: &str, text: String) -> Result<u64, String> {
    text.parse().map_err(|_| format!("{name} needs a number"))
}

fn parse(args: &[String]) -> Result<Args, String> {
    let mut out = Args::default();
    let mut it = args.iter();
    while let Some(arg) = it.next() {
        let mut value = || {
            it.next()
                .cloned()
                .ok_or_else(|| format!("{arg} needs a value"))
        };
        match arg.as_str() {
            "--node" => out.node = Some(value()?),
            "--to" => out.to = Some(value()?),
            "--from" => out.from = Some(value()?),
            "--bots" => out.bots = true,
            "--bot" | "--task" | "--run" | "--kind" | "--way" | "--conditions" | "--thread"
            | "--artifact" | "--action" | "--advice" | "--consequence" => {
                out.more.insert(arg[2..].into(), json!(value()?));
            }
            "--before" | "--limit" => {
                let n: u64 = number(arg, value()?)?;
                out.more.insert(arg[2..].into(), json!(n));
            }
            "--data" => {
                let data: Value =
                    serde_json::from_str(&value()?).map_err(|e| format!("--data: {e}"))?;
                out.more.insert("data".into(), data);
            }
            "--request" => out.request = Some(value()?),
            "--prefer" => out.prefer = Some(value()?),
            "--event" => out.event = Some(value()?),
            "--spec" => out.spec = Some(value()?),
            "--examples" => out.examples = Some(value()?),
            "--version" => {
                out.version = Some(value()?.parse().map_err(|_| "--version needs a number")?)
            }
            "--apply" => out.apply = true,
            "--confirm" => out.confirm = true,
            "--json" => {}
            a if a.starts_with("--") => return Err(format!("{a} is not known\n{USAGE}")),
            _ => out.words.push(arg.clone()),
        }
    }
    Ok(out)
}

fn send(method: &str, params: Value) -> Result<Value, String> {
    let line = json!({ "id": "deck-construct", "method": format!("deck.construct.{method}"), "params": params }).to_string();
    let reply = crate::send_line(&line).ok_or_else(|| {
        format!(
            "this server is not reachable at {}",
            crate::api::socket_path().display()
        )
    })?;
    let reply: Value = serde_json::from_str(&reply).map_err(|e| format!("bad reply: {e}"))?;
    if let Some(err) = reply.get("error") {
        let code = err["code"].as_str().unwrap_or("");
        let message = err["message"].as_str().unwrap_or("refused");
        if code == "invalid_request" {
            return Err("this server does not know bots yet: it needs an update".into());
        }
        return Err(format!("{code}: {message}"));
    }
    Ok(reply["result"].clone())
}

/// Who asks: the pane, else the bot whose run this is, with its token.
fn whose() -> (Option<String>, Option<(String, String)>) {
    let pane = std::env::var(crate::integration::HERDR_PANE_ID_ENV_VAR)
        .ok()
        .filter(|p| !p.is_empty());
    let run = deck_constructs::runs::here().filter(|_| pane.is_none());
    (pane, run)
}

/// On this server, or on `node` through Deck.
fn call(node: Option<&str>, method: &str, params: Value) -> Result<Value, String> {
    match node {
        None => send(method, params),
        Some(n) => {
            let wait_s = if method == "move" { 300 } else { 60 };
            let (pane, run) = whose();
            send(
                "relay.ask",
                json!({ "node": n, "method": method, "params": params, "wait_s": wait_s,
                    "pane": pane, "run": run.map(|(_, token)| token) }),
            )
        }
    }
}

fn read_text(path: &str) -> Result<String, String> {
    if path == "-" {
        let mut text = String::new();
        std::io::stdin()
            .read_to_string(&mut text)
            .map_err(|e| e.to_string())?;
        return Ok(text);
    }
    std::fs::read_to_string(path).map_err(|e| format!("{path}: {e}"))
}

fn read_json(path: &str) -> Result<Value, String> {
    serde_json::from_str(&read_text(path)?).map_err(|e| format!("{path}: {e}"))
}

/// The bot in a folder: `bot.json`, and every other file as its package.
fn package(dir: &str) -> Result<(Value, Value), String> {
    fn walk(
        root: &Path,
        dir: &Path,
        out: &mut serde_json::Map<String, Value>,
    ) -> Result<(), String> {
        for e in std::fs::read_dir(dir)
            .map_err(|e| format!("{}: {e}", dir.display()))?
            .flatten()
        {
            let (p, name) = (e.path(), e.file_name().to_string_lossy().into_owned());
            if name.starts_with('.') || name == "__pycache__" {
                continue;
            }
            if p.is_dir() {
                walk(root, &p, out)?;
                continue;
            }
            let rel = p
                .strip_prefix(root)
                .unwrap_or(&p)
                .to_string_lossy()
                .replace('\\', "/");
            if rel == "bot.json" {
                continue;
            }
            let text = std::fs::read_to_string(&p)
                .map_err(|e| format!("{rel}: {e} (a package holds text files only)"))?;
            out.insert(rel, json!(text));
        }
        Ok(())
    }
    let root = Path::new(dir);
    let spec = read_json(&root.join("bot.json").to_string_lossy())?;
    let mut files = serde_json::Map::new();
    walk(root, root, &mut files)?;
    Ok((spec, Value::Object(files)))
}

fn answer(a: &Args) -> Result<Value, String> {
    let node = a.node.as_deref();
    let word = |i: usize, what: &str| {
        a.words
            .get(i)
            .cloned()
            .ok_or_else(|| format!("{what} is missing\n{USAGE}"))
    };
    let id = || word(1, "ID");
    let revision = || -> Result<Value, String> {
        Ok(call(node, "get", json!({ "id": id()? }))?["revision"].clone())
    };
    let command = word(0, "a command")?;
    match command.as_str() {
        "nodes" => {
            if let Some(order) = &a.prefer {
                if whose().1.is_some() {
                    return Err("the order of the nodes is the user's to say, not a bot's".into());
                }
                let nodes: Vec<String> = (order.split(','))
                    .map(|n| n.trim().to_string())
                    .filter(|n| !n.is_empty())
                    .collect();
                deck_constructs::settings::Settings::prefer(
                    &crate::api::construct::settings_file(),
                    &nodes,
                )?;
            }
            let spec = match a.words.get(1) {
                Some(dir) => Some(package(dir)?.0),
                None => None,
            };
            send("nodes", json!({ "spec": spec }))
        }
        "list" => call(node, "list", json!({})),
        "show" => call(node, "get", json!({ "id": id()? })),
        "history" => call(node, "history", json!({ "id": id()? })),
        "files" => call(node, "files", json!({ "id": id()?, "version": a.version })),
        "diff" => {
            let from = (a.from.as_deref())
                .map(|n| {
                    n.parse::<u64>()
                        .map_err(|_| "--from needs a version's number")
                })
                .transpose()?;
            call(
                node,
                "diff",
                json!({ "id": id()?, "from": from, "version": a.version }),
            )
        }
        "check" => {
            let (spec, _) = package(&word(1, "DIR")?)?;
            call(node, "check", json!({ "spec": spec }))
        }
        "create" => {
            let (spec, files) = package(&word(1, "DIR")?)?;
            let (pane, run) = whose();
            let maker = match &run {
                Some((bot, _)) => Some(format!("bot:{bot}")),
                None => pane.clone(),
            };
            // Without a key of its own the bot itself is the request, whoever
            // asks. Contract 1 goes on as it was: this chat (or bot) and the name.
            let by_itself = a.request.is_none() && spec["contract"] != 1;
            let request = match &a.request {
                Some(key) => key.clone(),
                None if by_itself => {
                    let spec = deck_constructs::spec::Spec::parse(spec.clone())
                        .map_err(|e| format!("invalid_params: {e}"))?;
                    deck_constructs::place::request_key(&spec)
                }
                None => format!(
                    "{}:{}",
                    maker.as_deref().unwrap_or("shell"),
                    spec["name"].as_str().unwrap_or("")
                ),
            };
            let mut params = json!({ "request_id": request, "by_itself": by_itself,
                "made_by": maker, "spec": spec, "files": files });
            // On another node there is no such run: see `relay.ask`.
            if node.is_none() {
                params["run"] = json!(run.map(|(_, token)| token));
                params["pane"] = json!(pane);
            }
            call(node, "create", params)
        }
        "archive" => {
            let mut params = a.more.clone();
            params.insert("query".into(), json!(a.words[1..].join(" ")));
            call(node, "archive.list", Value::Object(params))
        }
        "restore" => call(
            node,
            "archive.restore",
            json!({ "id": id()?, "revision": revision()? }),
        ),
        "ledger" if a.bots => call(node, "ledger.bots", json!({})),
        "context" => {
            let (pane, run) = whose();
            let v = call(
                node,
                "ledger.context",
                json!({ "id": a.words.get(1), "task": a.more.get("task"), "pane": pane,
                    "run": run.filter(|_| a.words.len() < 2).map(|(_, token)| token) }),
            )?;
            // For a reader: as it is, not as JSON.
            println!("{}", v["text"].as_str().unwrap_or(""));
            Ok(Value::Null)
        }
        "postmortem" => {
            let mut v = call(node, "postmortem", json!({ "id": id()? }))?;
            let until = Instant::now() + Duration::from_secs(900);
            while matches!(v["state"].as_str(), Some("queued" | "running"))
                && v["error"].is_null()
                && Instant::now() < until
            {
                std::thread::sleep(Duration::from_secs(1));
                v = call(node, "postmortem", json!({ "id": id()?, "look": true }))?;
            }
            Ok(v)
        }
        "backup" => backup(a, node),
        "ledger" => {
            let mut params = a.more.clone();
            if let Some(from) = &a.from {
                params.insert("from_ms".into(), json!(number("--from", from.clone())?));
            }
            params.insert("query".into(), json!(a.words[1..].join(" ")));
            if let Some(to) = &a.to {
                params.insert("to_ms".into(), json!(number("--to", to.clone())?));
            }
            call(node, "ledger.search", Value::Object(params))
        }
        "migration" => call(node, "migration.get", json!({})),
        "holds" => call(node, "hold.list", json!({ "id": a.more.get("bot") })),
        "note" => {
            let (pane, run) = whose();
            let mut params = a.more.clone();
            if word(1, "KIND")? == "hold" {
                params.insert("hold".into(), json!(word(2, "H-N")?));
                params.insert("run".into(), json!(run.map(|(_, token)| token)));
                params.insert("pane".into(), json!(pane));
                return send("hold.note", Value::Object(params));
            }
            params.insert("kind".into(), json!(word(1, "KIND")?));
            word(2, "TEXT")?;
            params.insert("text".into(), json!(a.words[2..].join(" ")));
            params.insert("run".into(), json!(run.map(|(_, token)| token)));
            params.insert("pane".into(), json!(pane));
            send("ledger.note", Value::Object(params))
        }
        "update" => {
            let (spec, files) = package(&word(2, "DIR")?)?;
            call(
                node,
                "update",
                json!({ "id": id()?, "revision": revision()?, "spec": spec, "files": files }),
            )
        }
        "set" => {
            let mut set = serde_json::Map::new();
            for pair in a.words.iter().skip(2) {
                let (k, v) = pair
                    .split_once('=')
                    .ok_or_else(|| format!("{pair}: FIELD=JSON is needed"))?;
                // A plain word needs no quotes of its own.
                set.insert(
                    k.into(),
                    serde_json::from_str(v).unwrap_or_else(|_| json!(v)),
                );
            }
            if set.is_empty() {
                return Err(format!("nothing to set\n{USAGE}"));
            }
            call(
                node,
                "update",
                json!({ "id": id()?, "revision": revision()?, "set": set }),
            )
        }
        "trial" => {
            let event = a.event.as_deref().map(read_json).transpose()?;
            let params =
                json!({ "id": id()?, "version": a.version, "event": event, "apply": a.apply });
            let mut v = call(node, "trial", params)?;
            let until = Instant::now() + Duration::from_secs(900);
            while v["trial"]["state"] == "running" && Instant::now() < until {
                std::thread::sleep(Duration::from_secs(1));
                v = call(node, "get", json!({ "id": id()? }))?;
            }
            Ok(
                json!({ "id": v["id"], "trial": v["trial"], "running_version": v["version"], "state": v["state"] }),
            )
        }
        "advise" => call(node, "advise", json!({ "id": id()? })),
        "compare" if a.confirm => Err(
            "the user starts a comparison, on the bot's card in Deck: it costs calls of the day"
                .into(),
        ),
        "compare" => {
            let file = |f: &Option<String>| f.as_deref().map(read_json).transpose();
            call(
                node,
                "compare",
                json!({ "id": id()?, "spec": file(&a.spec)?, "examples": file(&a.examples)? }),
            )
        }
        "start" | "pause" | "stop" | "retry" => call(node, &command, json!({ "id": id()? })),
        "use" => call(
            node,
            "use",
            json!({ "id": id()?, "revision": revision()?, "version": a.version }),
        ),
        "resolve" => {
            let written = match word(3, "written or not-written")?.as_str() {
                "written" => true,
                "not-written" => false,
                other => return Err(format!("{other}: say written or not-written")),
            };
            call(
                node,
                "resolve",
                json!({ "id": id()?, "key": word(2, "KEY")?, "written": written }),
            )
        }
        "drop" => call(node, "drop", json!({ "id": id()?, "key": word(2, "KEY")? })),
        "event" => call(
            node,
            "event",
            json!({ "id": id()?, "event": read_json(&word(2, "FILE")?)? }),
        ),
        "tasks" => call(node, "task.list", json!({ "id": id()? })),
        "task" => {
            let action = word(3, "pause, resume, cancel or priority")?;
            let value = (action == "priority")
                .then(|| number("priority", word(4, "0 to 9")?))
                .transpose()?;
            call(
                node,
                "task.set",
                json!({ "id": id()?, "key": word(2, "KEY")?, "action": action, "value": value }),
            )
        }
        "move" => {
            let to = a.to.clone().ok_or("--to NAME is missing")?;
            // Deck carries it, also from here.
            call(
                Some(node.unwrap_or("")),
                "move",
                json!({ "id": id()?, "to": to }),
            )
        }
        "delete" => call(node, "delete", json!({ "id": id()?, "confirm": a.confirm })),
        other => Err(format!("{other} is not known\n{USAGE}")),
    }
}

fn backup(a: &Args, node: Option<&str>) -> Result<Value, String> {
    let name = a.words.get(2);
    let (method, params) = match a.words.get(1).map(String::as_str) {
        Some("list") | None => ("backup.list", json!({ "from": a.from })),
        Some("now") => ("backup.now", json!({})),
        Some("verify") => ("ledger.verify", json!({ "name": name, "from": a.from })),
        Some("restore") => {
            let name = name.ok_or("NAME is missing: `backup list` has them")?;
            let (pane, run) = whose();
            (
                "backup.restore",
                json!({ "name": name, "from": a.from, "id": a.more.get("bot"), "confirm": a.confirm,
                    "pane": pane, "run": run.map(|(_, token)| token) }),
            )
        }
        Some(other) => return Err(format!("backup {other} is not known\n{USAGE}")),
    };
    if node.is_some() || crate::running() {
        return call(node, method, params);
    }
    use crate::api::construct::{owner, root, settings_file};
    if whose().1.is_some() {
        return Err("a bot's run does this only through its server".into());
    }
    let now = deck_accounts::now_ms();
    deck_constructs::backup::offline(
        &root(),
        Some(&settings_file()),
        &owner(),
        method,
        &params,
        now,
    )?
    .map_err(|(code, why)| format!("{code}: {why}"))
}

/// `deck-server construct ...`; returns the exit code.
pub(crate) fn run(args: &[String]) -> i32 {
    if args.is_empty() || args[0] == "help" || args[0] == "--help" {
        println!("{USAGE}\n\n{}", include_str!("../../../docs/constructs.md"));
        return 0;
    }
    match parse(args).and_then(|a| answer(&a)) {
        Ok(Value::Null) => 0,
        Ok(v) => {
            println!("{}", serde_json::to_string_pretty(&v).unwrap_or_default());
            // A trial that failed is an answer, but not a success.
            i32::from(
                (v["trial"]["state"] == "failed" && args[0] == "trial")
                    || (v["ok"] == false && args[0] == "backup"),
            )
        }
        Err(e) => {
            eprintln!("{e}");
            1
        }
    }
}
