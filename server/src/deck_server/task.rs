//! `deck-server task ...`, in an agent's shell: tasks that outlive a session (ADR 0018).

use serde_json::{json, Map, Value};

const USAGE: &str = r#"usage: deck-server task <command>
  open TITLE --goal TEXT [--accept TEXT]... [--here] [--id ID] [--cwd DIR] [--priority 0-9]
       [--minutes N] [--attempts N] [--workers N] [--tokens N]
       [--role ROLE] [--to PROVIDER[/MODEL]]
                                begins a task that outlives this session; --here: this session works on it.
                                From a session that works on a task: a step of that task
  list                          the tasks of this server
  show [ID]                     one with its attempts, effects, reviews and steps
  brief [ID]                    what the next session of it is told
  plan FILE [ID]                its steps, each a task of its own; the server starts what is ready. The file:
                                {"steps":[{"id","title","task","role"?,"after":[ids],"writes":bool,
                                "review"?:{"of":id,"required":bool}}],"limits":{"minutes","attempts","workers","tokens"}}
                                limits: of the whole plan, but attempts: of each step. You hear of a step that is held
                                or failed, and once of one that is quiet for 15 min; it is not mended
  review ID --tree TREE --verdict passed|changes|unable [--findings FILE]
                                the word of the step that reviews ID; its `brief` says how
  route [ID]                    which provider and model it would go to now, and why no other
  kit [ID]                      what its last attempt got of the harness, and what is missing
  holds [ID]                    what of it waits for the user
  handover [ID] --why TEXT [--to PROVIDER[/MODEL]]
                                it goes on with another one, in the same pane; that one is told by `brief`
  note KIND TEXT [--id ID] [--way W --conditions C]
                                KIND: fact, hypothesis, attempt (needs --way and --conditions), decision, result, next
  effect E<N> --done | --not-done --proof TEXT [--id ID]
                                how something outside the folder ended, after somebody looked at the target
  done [ID] --result TEXT       it is reached, and what came out
  cancel ID                     it is given up, with its steps
Without ID: the task this session works on. Prints JSON (brief: text)."#;

/// Each takes a value; the second half are numbers.
const WORDS: [&str; 14] = [
    "--goal",
    "--id",
    "--cwd",
    "--way",
    "--conditions",
    "--proof",
    "--result",
    "--accept",
    "--role",
    "--to",
    "--why",
    "--tree",
    "--verdict",
    "--findings",
];
const NUMBERS: [&str; 6] = [
    "--priority",
    "--rev",
    "--minutes",
    "--attempts",
    "--workers",
    "--tokens",
];

fn parse(args: &[String]) -> Result<(Vec<String>, Map<String, Value>), String> {
    let (mut words, mut more) = (Vec::new(), Map::new());
    let mut accept = Vec::new();
    let mut limits = Map::new();
    let mut it = args.iter();
    while let Some(arg) = it.next() {
        let name = arg.trim_start_matches('-').to_string();
        let mut value = || it.next().ok_or_else(|| format!("{arg} needs a value"));
        match arg.as_str() {
            "--accept" => accept.push(value()?.clone()),
            a if WORDS.contains(&a) => drop(more.insert(name, json!(value()?))),
            a if NUMBERS.contains(&a) => {
                let n: u64 = value()?
                    .parse()
                    .map_err(|_| format!("{arg} needs a number"))?;
                let own = matches!(a, "--priority" | "--rev");
                let to = if own { &mut more } else { &mut limits };
                to.insert(name, json!(n));
            }
            "--here" => drop(more.insert(name, json!(true))),
            "--done" => drop(more.insert("done".into(), json!(true))),
            "--not-done" => drop(more.insert("done".into(), json!(false))),
            "--json" => {}
            a if a.starts_with("--") => return Err(format!("{a} is not known\n{USAGE}")),
            _ => words.push(arg.clone()),
        }
    }
    more.insert("accept".into(), json!(accept));
    more.insert("limits".into(), Value::Object(limits));
    Ok((words, more))
}

fn call(method: &str, mut params: Map<String, Value>) -> Result<Value, String> {
    let own = |name: &str| std::env::var(name).ok().filter(|v| !v.is_empty());
    params.insert(
        "pane".into(),
        json!(own(crate::integration::HERDR_PANE_ID_ENV_VAR)),
    );
    params.insert("mark".into(), json!(own(deck_constructs::run::MARK_ENV)));
    crate::api::construct::ask_self(&format!("deck.task.{method}"), Value::Object(params)).map_err(
        |e| match e.strip_prefix("unknown_method") {
            Some(_) => "tasks are off on this server: the user switches them on".into(),
            None => e,
        },
    )
}

fn file_json(file: &str) -> Result<Value, String> {
    let text = std::fs::read_to_string(file).map_err(|e| format!("{file}: {e}"))?;
    serde_json::from_str(&text).map_err(|e| format!("{file}: {e}"))
}

/// `<provider>` or `<provider>/<model>`
fn choice(word: &str) -> Value {
    match word.split_once('/') {
        Some((provider, model)) => json!({ "provider": provider, "model": model }),
        None => json!({ "provider": word }),
    }
}

/// The task the caller works on.
fn mine() -> Result<String, String> {
    let own = call("show", Map::from_iter([("mine".into(), json!(true))]))?;
    let id = own["task"]["id"].as_str();
    id.map(Into::into)
        .ok_or("this session works on no task".into())
}

fn here() -> Result<String, String> {
    let dir = std::env::current_dir().map_err(|e| e.to_string())?;
    Ok(dir.to_string_lossy().into_owned())
}

fn answer(args: &[String]) -> Result<Value, String> {
    let (words, mut more) = parse(args)?;
    let word = |n: usize, what: &str| {
        let found = words.get(n).cloned();
        found.ok_or_else(|| format!("{what} is missing\n{USAGE}"))
    };
    let command = word(0, "a command")?;
    let named = |n: usize, more: &Map<String, Value>| match (words.get(n), more.get("id")) {
        (Some(id), _) => Ok(json!(id)),
        (None, Some(id)) => Ok(id.clone()),
        (None, None) => mine().map(|id| json!(id)),
    };
    match command.as_str() {
        "open" => {
            more.insert("title".into(), json!(word(1, "TITLE")?));
            if let Some(to) = more.remove("to") {
                more.insert("fixed".into(), choice(to.as_str().unwrap_or("")));
            }
            if !more.contains_key("cwd") {
                more.insert("cwd".into(), json!(here()?));
            }
        }
        "list" => drop(more.insert("from_cwd".into(), json!(here()?))),
        "review" => {
            if let Some(file) = more.remove("findings") {
                more.insert("findings".into(), file_json(file.as_str().unwrap_or(""))?);
            }
            more.insert("id".into(), json!(word(1, "ID")?));
        }
        "handover" | "plan" => {
            let plan = command == "plan";
            if plan {
                more.insert("plan".into(), file_json(&word(1, "FILE")?)?);
            }
            let id = named(if plan { 2 } else { 1 }, &more)?;
            if !more.contains_key("rev") {
                let task = call("show", Map::from_iter([("id".into(), id.clone())]))?;
                more.insert("rev".into(), task["task"]["rev"].clone());
            }
            if let Some(to) = more.remove("to") {
                more.insert("to".into(), choice(to.as_str().unwrap_or("")));
            }
            more.insert("id".into(), id);
        }
        "show" | "brief" | "done" | "route" | "kit" | "holds" => {
            let id = named(1, &more)?;
            more.insert("from_cwd".into(), json!(here()?));
            more.insert("id".into(), id);
        }
        "cancel" => drop(more.insert("id".into(), json!(word(1, "ID")?))),
        "note" => {
            more.insert("kind".into(), json!(word(1, "KIND")?));
            more.insert("text".into(), json!(word(2, "TEXT")?));
            let id = named(9, &more)?;
            more.insert("id".into(), id);
        }
        "effect" => {
            more.insert("effect".into(), json!(word(1, "E<N>")?));
            if !more.contains_key("done") {
                return Err("--done or --not-done is missing: what does the target say?".into());
            }
            let id = named(9, &more)?;
            more.insert("id".into(), id);
        }
        other => return Err(format!("{other} is not known\n{USAGE}")),
    }
    call(&command, more)
}

/// Returns the exit code.
pub(crate) fn run(args: &[String]) -> i32 {
    if args.is_empty() || args[0] == "help" || args[0] == "--help" {
        println!("{USAGE}");
        return 0;
    }
    match answer(args) {
        Ok(v) => {
            match v["text"].as_str() {
                Some(text) => println!("{text}"),
                None => println!("{}", serde_json::to_string_pretty(&v).unwrap_or_default()),
            }
            0
        }
        Err(e) => {
            eprintln!("{e}");
            1
        }
    }
}
