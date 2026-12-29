//! The words of `deck-server role ...` and `deck-server harness ...`, as the
//! method and the parameters they mean. Here and not beside the commands,
//! because the tests of this crate run in CI.

use serde_json::{json, Map, Value};

pub const ROLE: &str = "usage: deck-server role <command>
  list                                  every role, also archived ones
  show ID [--version N]                 one, as it is and with its parents worked in
  create ID FILE [--title T]            FILE (- = stdin): JSON with purpose, instructions, result, accept[], needs[],
                                        limits {minutes, attempts, workers, tokens}, may_delegate, prefer[], parent, scope.
                                        With a parent: lists add to its lists, limits only narrow, instructions follow its own.
                                        A role you make counts at once in your task, elsewhere when the user has taken it
  edit ID FILE --revision N [--note T]  a new version; FILE: only the fields that change;
                                        --version N: on that one, else on the one that counts
  clone ID NEW                          a copy of your own
  diff ID FROM TO                       what differs between two versions, changes of a parent included
  export ID | import FILE [--as NEW]
  pin ID --revision N [--off]           no automatic change any more
  archive ID --revision N [--off]       nobody can choose it; its history and running work stay
  delete ID --revision N                only what nothing refers to
  rollback ID --version N --revision N  that version counts again, under its parents as they are now
--revision: the one you saw in `show`; if somebody was faster, it is a conflict.";

fn number(what: &str, text: &str) -> Result<Value, String> {
    let n: Result<u64, _> = text.parse();
    n.map(|n| json!(n))
        .map_err(|_| format!("{what} needs a number"))
}

/// The method and its parameters. `read`: the text of a file.
pub fn role(
    args: &[String],
    read: &dyn Fn(&str) -> Result<String, String>,
) -> Result<(String, Value), String> {
    let mut params = Map::new();
    let mut words: Vec<&str> = Vec::new();
    let mut off = false;
    let mut args = args.iter();
    while let Some(arg) = args.next() {
        let mut value = || args.next().ok_or(format!("{arg} needs a value"));
        match arg.as_str() {
            "--version" | "--revision" => {
                let n = number(arg, value()?)?;
                params.insert(arg[2..].into(), n);
            }
            "--title" | "--note" | "--as" => {
                let text = json!(value()?);
                params.insert(arg[2..].into(), text);
            }
            "--off" => off = true,
            _ if arg.len() > 1 && arg.starts_with('-') => return Err(format!("unknown: {arg}")),
            _ => words.push(arg),
        }
    }
    let command = *words.first().ok_or("which command?")?;
    let takes: &[&str] = match command {
        "list" => &[],
        "show" | "export" | "pin" | "archive" | "delete" | "rollback" => &["id"],
        "create" | "edit" => &["id", "role"],
        "clone" => &["id", "as"],
        "diff" => &["id", "from", "to"],
        "import" => &["role"],
        _ => return Err(format!("unknown command {command}\n{ROLE}")),
    };
    if words.len() != takes.len() + 1 {
        let takes = takes.join(" ").to_uppercase();
        return Err(format!("role {command} takes: {takes}"));
    }
    for (name, word) in takes.iter().zip(&words[1..]) {
        let value = match *name {
            "role" => serde_json::from_str(&read(word)?).map_err(|e| format!("{word}: {e}"))?,
            "from" | "to" => number(name, word)?,
            _ => json!(word),
        };
        params.insert(name.to_string(), value);
    }
    match command {
        "pin" => drop(params.insert("pinned".into(), json!(!off))),
        "archive" => drop(params.insert("archived".into(), json!(!off))),
        _ if off => return Err("--off goes with pin and archive".into()),
        _ => {}
    }
    Ok((command.into(), Value::Object(params)))
}

pub const HARNESS: &str = "usage: deck-server harness <command>
  find WORDS... [--kind K] [--limit N]  what there is for your task, the nearest first; without WORDS: all of a kind.
                                        K: skill, agent, command, mcp, role, learned
  get ID                                one in full, to read
  use ID                                the same, and you work with it";

/// The same for the index.
pub fn harness(args: &[String]) -> Result<(&'static str, Value), String> {
    let (command, rest) = args.split_first().ok_or("which command?")?;
    match command.as_str() {
        "find" => {
            let mut words: Vec<&str> = Vec::new();
            let mut params = json!({});
            let mut rest = rest.iter();
            while let Some(arg) = rest.next() {
                let mut value = || rest.next().ok_or(format!("{arg} needs a value"));
                match arg.as_str() {
                    "--kind" => params["kind"] = json!(value()?),
                    "--limit" => {
                        let n: Result<usize, _> = value()?.parse();
                        params["limit"] = json!(n.map_err(|_| "--limit needs a number")?);
                    }
                    _ => words.push(arg),
                }
            }
            params["words"] = json!(words.join(" "));
            Ok(("find", params))
        }
        "get" | "use" => match rest {
            [id] => Ok((
                if command == "get" { "get" } else { "use" },
                json!({ "id": id }),
            )),
            _ => Err(format!("harness {command} takes: ID")),
        },
        _ => Err(format!("unknown command {command}\n{HARNESS}")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_words_of_role() {
        let ask = |line: &str| {
            let args: Vec<String> = line.split(' ').map(str::to_string).collect();
            role(&args, &|_| Ok(r#"{"purpose":"p"}"#.into()))
        };
        let is = |line: &str, method: &str, params: Value| {
            assert_eq!(ask(line), Ok((method.to_string(), params)), "{line}");
        };
        is("list", "list", json!({}));
        is(
            "create sql f.json --title SQL",
            "create",
            json!({"id": "sql", "title": "SQL", "role": {"purpose": "p"}}),
        );
        is(
            "edit sql - --revision 3",
            "edit",
            json!({"id": "sql", "revision": 3, "role": {"purpose": "p"}}),
        );
        is(
            "clone sql sql-2",
            "clone",
            json!({"id": "sql", "as": "sql-2"}),
        );
        is(
            "diff sql 1 2",
            "diff",
            json!({"id": "sql", "from": 1, "to": 2}),
        );
        is(
            "pin sql --revision 1 --off",
            "pin",
            json!({"id": "sql", "revision": 1, "pinned": false}),
        );
        for bad in [
            "show",
            "diff sql 1",
            "diff sql a b",
            "list --off",
            "frob x",
            "show x --y",
        ] {
            assert!(ask(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn the_words_of_harness() {
        let ask = |line: &str| {
            let args: Vec<String> = line.split(' ').map(str::to_string).collect();
            harness(&args)
        };
        assert_eq!(
            ask("find slow query --kind skill --limit 3"),
            Ok((
                "find",
                json!({"words": "slow query", "kind": "skill", "limit": 3})
            ))
        );
        assert_eq!(
            ask("use user/skill/a"),
            Ok(("use", json!({"id": "user/skill/a"})))
        );
        for bad in ["get", "find --limit x", "frob"] {
            assert!(ask(bad).is_err(), "{bad}");
        }
    }
}
