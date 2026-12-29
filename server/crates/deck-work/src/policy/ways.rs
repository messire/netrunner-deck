//! The ways a machine's own methods let text out: a transfer, SYNC, a clone,
//! an excerpt for Deck's own `claude -p`. Asked where the text is, before any
//! of it leaves.
//!
//! The ledger's search, `task list` and `work list` ask [`super::What::See`]
//! for each row, before rows are counted or ranked.

use serde_json::Value;

use super::{Decision, Policy, Rulebook, What, Who};

/// What this module cannot know by itself.
pub trait Knows {
    /// A path as it is on the disk.
    fn real(&self, path: &str) -> String;
    /// A session by its id: its folder, and what it is bound by. `Err`: it
    /// cannot be told, and nothing of it leaves.
    fn session(&self, id: &str) -> Result<Who, String>;
    /// This node's id.
    fn here(&self) -> String;
}

/// The refusal of one of these methods; any other is none of them.
///
/// * `deck.transfer.export.start` and `deck.harness.sync.get` name in `to` the
///   node it goes to (its id, as in `nodes` of the policy).
/// * `deck.archive.excerpt` names in `account` and `model` who will read it.
///   Who names nothing gets nothing of a limited project.
pub fn leaves(
    book: &Rulebook,
    method: &str,
    params: &Value,
    knows: &dyn Knows,
) -> Result<(), String> {
    if book.off() {
        return Ok(());
    }
    let text = |k: &str| params[k].as_str().map(str::to_string);
    let list = |k: &str| params[k].as_array().cloned().unwrap_or_default();
    let of = |path: &str| Who {
        cwd: Some(knows.real(path)),
        ..Default::default()
    };
    let mut who: Vec<Who> = Vec::new();
    let what = match method {
        "deck.transfer.export.start" => {
            who.extend(text("repo").map(|p| of(&p)));
            let trees = list("worktrees");
            who.extend(trees.iter().filter_map(|w| Some(of(w["path"].as_str()?))));
            for s in list("sessions") {
                who.extend(s["cwd"].as_str().map(&of));
                who.push(knows.session(s["session_id"].as_str().unwrap_or(""))?);
            }
            What::Place {
                node: text("to").unwrap_or_default(),
            }
        }
        "deck.harness.sync.get" => {
            let repos = list("repos");
            who.extend(repos.iter().filter_map(|r| Some(of(r["root"].as_str()?))));
            What::Place {
                node: text("to").unwrap_or_default(),
            }
        }
        // What is cloned comes here.
        "deck.git.clone.start" => {
            who.extend(text("path").map(|p| of(&p)));
            What::Place { node: knows.here() }
        }
        "deck.archive.excerpt" => {
            for id in text("id").unwrap_or_default().split('+') {
                let mut w = knows.session(id)?;
                (w.account, w.model) = (text("account"), text("model"));
                w.provider = w
                    .account
                    .as_ref()
                    .and_then(|a| Some(a.split_once(':')?.0.into()));
                who.push(w);
            }
            What::Send
        }
        _ => return Ok(()),
    };
    if let super::Loaded::Broken(_) = &book.file {
        who.push(Who::default());
    }
    for w in &who {
        let bound = book.class(w).is_some();
        let nameless = match &what {
            What::Send => w.account.is_none(),
            What::Place { node } => node.is_empty(),
            _ => false,
        };
        if bound && nameless {
            return Err("this project is limited by its policy, and it was not said who gets it: a newer Deck says it".into());
        }
        match book.decide(w, &what) {
            Decision::Allowed { .. } => {}
            Decision::Denied { why, .. } => return Err(why),
            Decision::Ask { risk, .. } => return Err(risk),
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::super::{Class, Loaded};
    use super::*;
    use serde_json::json;

    struct Here;
    impl Knows for Here {
        fn real(&self, path: &str) -> String {
            path.into()
        }
        fn session(&self, id: &str) -> Result<Who, String> {
            let cwd = |c: &str| Who {
                cwd: Some(c.into()),
                ..Default::default()
            };
            match id {
                "own" => Ok(cwd("/w/acme")),
                "free" => Ok(cwd("/x")),
                "read-it" => Ok(Who {
                    class: Some(Class::Private),
                    seen: vec!["/w/acme".into()],
                    ..cwd("/x")
                }),
                _ => Err("nobody knows it".into()),
            }
        }
        fn here(&self) -> String {
            "node-a".into()
        }
    }

    fn goes(book: &Rulebook, method: &str, params: Value) -> bool {
        leaves(book, method, &params, &Here).is_ok()
    }

    /// The canary: what a private project has leaves by none of these to a
    /// node or an account that is not named, and by all to one that is.
    #[test]
    fn nothing_of_a_limited_project_leaves_to_another_node_or_account() {
        let file = json!({ "projects": { "/w/acme": { "data": "private", "accounts": ["claude:a"], "nodes": ["node-a", "node-b"] } } });
        let acme = Rulebook::new(Loaded::of(Ok(Some(file.to_string()))));
        let none = Rulebook::new(Loaded::None);
        let broken = Rulebook::new(Loaded::Broken("x".into()));
        let ways = [
            (
                "deck.transfer.export.start",
                json!({ "kind": "repo", "repo": "/w/acme" }),
                "to",
            ),
            (
                "deck.transfer.export.start",
                json!({ "repo": "/x", "worktrees": [{ "path": "/w/acme/t" }] }),
                "to",
            ),
            (
                "deck.transfer.export.start",
                json!({ "repo": "/x", "sessions": [{ "session_id": "read-it", "cwd": "/x" }] }),
                "to",
            ),
            (
                "deck.harness.sync.get",
                json!({ "ids": [], "repos": [{ "key": "k", "root": "/w/acme" }] }),
                "to",
            ),
            ("deck.archive.excerpt", json!({ "id": "own" }), "account"),
            (
                "deck.archive.excerpt",
                json!({ "id": "free+read-it" }),
                "account",
            ),
        ];
        for (method, params, field) in ways {
            let (yes, no) = if field == "to" {
                ("node-b", "node-c")
            } else {
                ("claude:a", "claude:b")
            };
            let with = |v: &str| {
                let mut p = params.clone();
                p[field] = json!(v);
                p
            };
            assert!(goes(&acme, method, with(yes)), "{method} {params}");
            assert!(!goes(&acme, method, with(no)), "{method} {params}");
            assert!(
                !goes(&acme, method, params.clone()),
                "an old Deck names nobody: {method} {params}"
            );
            assert!(goes(&none, method, params.clone()), "{method} {params}");
            assert!(!goes(&broken, method, with(yes)), "{method} {params}");
        }
        assert!(goes(&acme, "deck.archive.excerpt", json!({ "id": "free" })));
        assert!(!goes(
            &acme,
            "deck.archive.excerpt",
            json!({ "id": "?", "account": "claude:a" })
        ));
        assert!(goes(
            &acme,
            "deck.transfer.export.start",
            json!({ "repo": "/x" })
        ));
        assert!(goes(
            &acme,
            "deck.git.clone.start",
            json!({ "path": "/w/acme/new" })
        ));
        assert!(goes(&acme, "deck.archive.scan", json!({})));
    }
}
