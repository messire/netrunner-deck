//! What a call does outside the worktree: push, pull request, merge, publish,
//! deploy, a writing tool. Read from its words, as ICE's rules are; a command
//! put together while it runs, or inside a script, is not seen.

use std::sync::LazyLock;

use regex::Regex;
use serde_json::Value;

use super::{paths, shell};

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Deed {
    /// `push`, `pr`, `merge`, `publish`, `deploy` or `tool`.
    pub kind: &'static str,
    /// The remote or repository, as far as the call says.
    pub place: Option<String>,
    /// The branch, number, package, or what a tool or a deploy names.
    pub what: Option<String>,
    pub version: Option<String>,
    /// The folder it is done in.
    pub dir: String,
    /// Its end is the end of the whole call.
    pub last: bool,
}

static DEPLOY: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"(?i)^(kubectl\s+(apply|delete|create|replace|patch|scale|rollout\s+(restart|undo|pause|resume)|set)|helm\s+(install|upgrade|uninstall|rollback)|terraform\s+(apply|destroy|import)|pulumi\s+(up|destroy)|az\s+(deployment|webapp\s+deploy)|gcloud\s+\S+\s+deploy|fly\s+deploy|railway\s+up|vercel\b.*--prod)\b",
    )
    .expect("a fixed pattern")
});
static MERGE_API: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"repos/([^/\s]+/[^/\s]+)/pulls/(\d+)/merge\b").expect("a fixed pattern")
});
static PULLS_API: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"repos/([^/\s]+/[^/\s]+)/pulls$").expect("a fixed pattern"));
static PULL_URL: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"github\.com/([^/\s]+/[^/\s]+)/pull/(\d+)").expect("a fixed pattern")
});
/// The words of a tool's name that say what it does; the first one counts, so
/// `get_settings` and `list_merge_requests` read.
const WRITES: &[&str] = &[
    "create", "update", "delete", "remove", "send", "post", "write", "edit", "add", "set", "merge",
    "publish", "upload", "move", "reply", "close", "archive", "execute", "deploy", "apply",
    "start", "stop", "cancel", "run", "put", "insert", "rename", "copy", "restore",
];
const READS: &[&str] = &[
    "read", "get", "list", "search", "find", "view", "show", "fetch", "query", "describe", "stat",
    "look", "count", "check", "status", "download", "tree",
];

/// What a tool of an MCP server does, by its name: `Some(true)` it changes
/// something, `Some(false)` it reads.
fn does(tool: &str) -> Option<bool> {
    let name = tool.rsplit("__").next().unwrap_or(tool);
    let mut words = vec![String::new()];
    let mut small = false;
    for c in name.chars() {
        if !c.is_alphanumeric() || (c.is_uppercase() && small) {
            words.push(String::new());
        }
        small = c.is_lowercase();
        if let (true, Some(w)) = (c.is_alphanumeric(), words.last_mut()) {
            w.extend(c.to_lowercase());
        }
    }
    words.iter().find_map(|w| {
        let is = |all: &[&str]| all.contains(&w.as_str());
        is(WRITES).then_some(true).or(is(READS).then_some(false))
    })
}

fn writes(tool: &str) -> bool {
    does(tool) == Some(true)
}

/// Only what is known to read does.
pub(super) fn reads(tool: &str) -> bool {
    does(tool) == Some(false)
}

/// A name for what must not be kept as it was said: it may carry a secret.
fn named(short: &str, whole: &str) -> String {
    use sha2::{Digest, Sha256};
    let hash = Sha256::digest(whole);
    let hash: String = hash.iter().take(8).map(|b| format!("{b:02x}")).collect();
    format!("{short} {hash}")
}

pub fn deeds(tool: &str, input: &Value, cwd: &str) -> Vec<Deed> {
    match tool {
        "Bash" | "PowerShell" => {
            let left = input["run_in_background"].as_bool() == Some(true);
            in_shell(input["command"].as_str().unwrap_or(""), cwd, !left, 0)
        }
        _ if tool.starts_with("mcp__") && writes(tool) => vec![of_tool(tool, input, cwd)],
        _ => Vec::new(),
    }
}

fn of_tool(tool: &str, input: &Value, cwd: &str) -> Deed {
    let field = |names: &[&str]| {
        names.iter().find_map(|n| match &input[*n] {
            Value::String(s) if !s.is_empty() => Some(s.clone()),
            Value::Number(n) => Some(n.to_string()),
            _ => None,
        })
    };
    let repo = match (field(&["owner"]), field(&["repo", "repository"])) {
        (Some(o), Some(r)) => Some(format!("{o}/{r}")),
        (_, r) => r,
    };
    let name = tool.rsplit("__").next().unwrap_or(tool).to_lowercase();
    let (kind, place, what) = if name.contains("merge") {
        let number = [
            "pull_number",
            "pullNumber",
            "number",
            "merge_request_iid",
            "iid",
        ];
        ("merge", repo, field(&number))
    } else if name.contains("create_pull_request") || name.contains("create_merge_request") {
        ("pr", repo, field(&["head", "source_branch"]))
    } else {
        ("tool", None, Some(named(tool, &input.to_string())))
    };
    Deed {
        kind,
        place,
        what,
        version: None,
        dir: paths::real(cwd, cwd),
        last: true,
    }
}

/// The value of one of these switches, `--x V` or `--x=V`.
fn switch(all: &[String], names: &[&str]) -> Option<String> {
    all.iter().enumerate().find_map(|(i, w)| {
        if names.contains(&w.as_str()) {
            return all.get(i + 1).cloned();
        }
        let (name, value) = w.split_once('=')?;
        names.contains(&name).then(|| value.to_string())
    })
}

/// The words that are no switch and no value of one of `valued`.
fn plain<'a>(all: &'a [String], valued: &[&str]) -> Vec<&'a str> {
    let mut out = Vec::new();
    let mut skip = false;
    for w in all {
        if std::mem::take(&mut skip) {
        } else if w.starts_with('-') {
            skip = valued.contains(&w.as_str());
        } else {
            out.push(w.as_str());
        }
    }
    out
}

fn in_shell(command: &str, cwd: &str, ends: bool, depth: u8) -> Vec<Deed> {
    let mut out: Vec<Deed> = Vec::new();
    let mut dir = paths::real(cwd, cwd);
    let ends = ends && !command.trim_end().ends_with('&');
    let mut all = shell::all_pipelines(command);
    all.retain(|p| p.parts.iter().any(|x| !x.trim().is_empty()));
    let count = all.len();
    for (i, line) in all.iter().enumerate() {
        let last = ends && i + 1 == count && line.parts.len() == 1;
        for part in &line.parts {
            let program = shell::program(part).to_lowercase();
            let words: Vec<String> = paths::words(part)
                .into_iter()
                .filter(|w| !w.into)
                .map(|w| w.text)
                .collect();
            let named = |w: &String| {
                let name = w.rsplit(['/', '\\']).next().unwrap_or(w).to_lowercase();
                name.trim_end_matches(".exe").trim_end_matches(".cmd") == program
            };
            let Some(at) = words.iter().position(named) else {
                continue;
            };
            let rest = &words[at + 1..];
            if matches!(program.as_str(), "cd" | "pushd" | "set-location") {
                if let Some(to) = plain(rest, &[]).last() {
                    dir = paths::real(to, &dir);
                }
                continue;
            }
            if shell::is_shell(&program) && depth < 4 {
                let text = rest.iter().find(|w| w.contains(char::is_whitespace));
                let text = text.cloned().unwrap_or_else(|| line.fed.clone());
                out.extend(in_shell(&text, &dir, last, depth + 1));
                // `echo 'gh pr merge 1' | sh`
                if text.is_empty() && line.parts.len() > 1 {
                    for w in paths::words(&line.parts[0]) {
                        out.extend(in_shell(&w.text, &dir, false, depth + 1));
                    }
                }
                continue;
            }
            out.extend(of_program(&program, rest, &dir, last));
        }
    }
    // Two in one call: the end of the call says nothing of the first.
    if out.len() > 1 {
        out.iter_mut().for_each(|d| d.last = false);
    }
    out
}

fn of_program(program: &str, rest: &[String], dir: &str, last: bool) -> Vec<Deed> {
    let deed = |kind, place: Option<String>, what: Option<String>| Deed {
        kind,
        place,
        what,
        version: None,
        dir: dir.into(),
        last,
    };
    if rest.iter().any(|w| w == "--help") {
        return Vec::new();
    }
    // A branch whose name is made while it runs.
    let made = |w: &str| shell::made(w);
    match program {
        "git" => {
            let valued = ["-C", "-c", "--git-dir", "--work-tree"];
            let Some(at) = rest.iter().position(|w| w == "push") else {
                return Vec::new();
            };
            if plain(&rest[..at], &valued).iter().any(|w| !w.is_empty()) {
                return Vec::new(); // `git stash push`, `git log push`
            }
            let dir = switch(&rest[..at], &["-C"]).map_or(dir.into(), |d| paths::real(&d, dir));
            let rest = &rest[at + 1..];
            if rest.iter().any(|w| w == "--dry-run" || w == "-n") {
                return Vec::new();
            }
            let named = plain(rest, &["-o", "--push-option", "--repo", "--receive-pack"]);
            let place = named.first().map(|r| r.to_string());
            let one = |what: Option<String>| Deed {
                dir: dir.clone(),
                ..deed("push", place.clone(), what)
            };
            if rest
                .iter()
                .any(|w| w == "--all" || w == "--mirror" || w == "--tags")
            {
                return vec![one(Some("*".into()))];
            }
            let refs = named.iter().skip(1).map(|r| {
                let to = r.rsplit(':').next().unwrap_or(r).trim_start_matches('+');
                let to = to.trim_start_matches("refs/heads/");
                let to = if made(to) { "*" } else { to };
                Some(to.to_string()).filter(|t| t != "HEAD")
            });
            let refs: Vec<Deed> = refs.map(one).collect();
            if refs.is_empty() {
                vec![one(None)]
            } else {
                refs
            }
        }
        "gh" if rest.iter().any(|w| w == "-h" || w == "--dry-run") => Vec::new(),
        "gh" => {
            let repo = switch(rest, &["-R", "--repo"]);
            let said = plain(rest, &["-R", "--repo"]);
            let of_url = |c: Option<regex::Captures>| {
                let c = c?;
                Some((c[1].to_string(), c[2].to_string()))
            };
            match said.get(..2).unwrap_or(&said) {
                ["pr", "create" | "new"] => {
                    let head = switch(rest, &["-H", "--head"]);
                    let head = head.map(|h| h.rsplit(':').next().unwrap_or(&h).to_string());
                    // Mostly `$(git branch --show-current)`: as if it was not said.
                    vec![deed("pr", repo, head.filter(|h| !made(h)))]
                }
                ["pr", "merge"] if rest.iter().any(|w| w == "--disable-auto") => Vec::new(),
                ["pr", "merge"] => {
                    // It merges later, or never.
                    let last = last && !rest.iter().any(|w| w == "--auto");
                    let deed = |kind, place, what| Deed {
                        last,
                        ..deed(kind, place, what)
                    };
                    let which = said.get(2).map(|w| w.trim_start_matches('#').to_string());
                    match of_url(PULL_URL.captures(which.as_deref().unwrap_or(""))) {
                        Some((repo, n)) => vec![deed("merge", Some(repo), Some(n))],
                        None => vec![deed("merge", repo, which)],
                    }
                }
                ["release", "create" | "delete" | "edit" | "upload"] => {
                    let tag = said.get(2).map(|w| w.to_string());
                    vec![Deed {
                        version: tag,
                        ..deed("publish", None, Some(repo.unwrap_or("release".into())))
                    }]
                }
                ["api", ..] => {
                    let text = rest.join(" ");
                    let sends = rest.iter().any(|w| {
                        matches!(
                            w.as_str(),
                            "-f" | "-F" | "--field" | "--raw-field" | "--input"
                        )
                    }) || switch(rest, &["-X", "--method"])
                        .is_some_and(|m| m == "POST");
                    if let Some((repo, n)) = of_url(MERGE_API.captures(&text)) {
                        vec![deed("merge", Some(repo), Some(n))]
                    } else if text.contains("mergePullRequest") {
                        vec![deed("merge", None, None)]
                    } else if text.contains("createPullRequest") {
                        vec![deed("pr", None, None)]
                    } else if let (true, Some(c)) =
                        (sends, rest.iter().find_map(|w| PULLS_API.captures(w)))
                    {
                        let head = rest.iter().find_map(|w| w.strip_prefix("head="));
                        let head = head.map(|h| h.rsplit(':').next().unwrap_or(h).to_string());
                        vec![deed("pr", Some(c[1].to_string()), head)]
                    } else {
                        Vec::new()
                    }
                }
                _ => Vec::new(),
            }
        }
        "npm" | "pnpm" | "yarn" | "cargo" | "poetry" | "twine" | "docker" | "podman" => {
            let does = plain(rest, &[]);
            let first = does.first().copied().unwrap_or("");
            let fits = match program {
                "twine" => first == "upload",
                "docker" | "podman" => first == "push",
                _ => first == "publish",
            };
            if !fits || rest.iter().any(|w| w == "--dry-run") {
                return Vec::new();
            }
            let (name, version) = match does
                .get(1)
                .filter(|_| matches!(program, "docker" | "podman"))
            {
                Some(image) => match image.rsplit_once(':') {
                    Some((n, v)) if !v.contains('/') => (Some(n.to_string()), Some(v.to_string())),
                    _ => (Some(image.to_string()), Some("latest".into())),
                },
                None => (switch(rest, &["-p", "--package"]), None),
            };
            vec![Deed {
                version,
                ..deed("publish", None, name)
            }]
        }
        _ => {
            let line = format!("{program} {}", rest.join(" "));
            let found = DEPLOY.find(&line);
            found
                .map(|m| {
                    deed("deploy", None, {
                        let short: Vec<&str> = m.as_str().split_whitespace().take(2).collect();
                        Some(named(&short.join(" "), &line))
                    })
                })
                .into_iter()
                .collect()
        }
    }
}

/// Does it go to the network by itself? With the host, where it is said.
pub fn network(tool: &str, input: &Value) -> Option<Option<String>> {
    let host = |url: &str| {
        let rest = url.split_once("://")?.1;
        let end = rest
            .find(['/', '?', '#', '\'', '"', ' '])
            .unwrap_or(rest.len());
        let name = rest[..end].rsplit('@').next()?;
        Some(name.split(':').next()?.to_lowercase())
    };
    match tool {
        "WebFetch" => Some(input["url"].as_str().and_then(host)),
        "WebSearch" => Some(None),
        "Bash" | "PowerShell" => {
            const GO: [&str; 9] = [
                "curl",
                "wget",
                "ssh",
                "scp",
                "sftp",
                "rsync",
                "ftp",
                "invoke-webrequest",
                "invoke-restmethod",
            ];
            let all = shell::parts(input["command"].as_str().unwrap_or(""));
            let part = all
                .iter()
                .find(|p| GO.contains(&shell::program(p).to_lowercase().as_str()))?;
            let to = part.find("http").and_then(|i| host(&part[i..]));
            Some(to)
        }
        _ => None,
    }
}

/// Does it start another program that speaks to a model? That one would not
/// know what this session is bound by.
pub fn starts_model(tool: &str, input: &Value) -> bool {
    if !matches!(tool, "Bash" | "PowerShell") {
        return false;
    }
    let asks = |line: &str| {
        shell::parts(line).iter().any(|part| {
            let has = |all: &[&str]| part.split_whitespace().any(|w| all.contains(&w));
            match shell::program(part) {
                "claude" | "gemini" => has(&["-p", "--print", "--prompt"]),
                "codex" => has(&["exec", "e"]),
                _ => false,
            }
        })
    };
    let command = input["command"].as_str().unwrap_or("");
    asks(command)
        || shell::parts(command).iter().any(|part| {
            shell::is_shell(shell::program(part))
                && paths::words(part).iter().any(|w| asks(&w.text))
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn of(command: &str) -> Vec<(&'static str, String, String, bool)> {
        let all = deeds("Bash", &json!({ "command": command }), "/w/app");
        let text = |t: &Option<String>| t.clone().unwrap_or("?".into());
        all.iter()
            .map(|d| (d.kind, text(&d.place), text(&d.what), d.last))
            .collect()
    }

    #[test]
    fn what_a_command_does_outside_is_read_with_its_target() {
        for (command, kind, place, what, last) in [
            ("git push", "push", "?", "?", true),
            (
                "git push -u origin work/a",
                "push",
                "origin",
                "work/a",
                true,
            ),
            (
                "git push origin HEAD:refs/heads/main",
                "push",
                "origin",
                "main",
                true,
            ),
            ("git push origin HEAD", "push", "origin", "?", true),
            ("git push --all origin", "push", "origin", "*", true),
            (
                "cd x && git -C ../y push origin a",
                "push",
                "origin",
                "a",
                true,
            ),
            ("git push origin a; true", "push", "origin", "a", false),
            ("git push origin a | tee log", "push", "origin", "a", false),
            ("git push origin a &", "push", "origin", "a", false),
            (
                "gh pr create --title x --head me:work/a",
                "pr",
                "?",
                "work/a",
                true,
            ),
            (
                "gh pr create -R acme/app --title 'x; y' && echo ok",
                "pr",
                "acme/app",
                "?",
                false,
            ),
            ("bash -c 'gh pr create --title x'", "pr", "?", "?", true),
            ("gh pr merge 12 --squash", "merge", "?", "12", true),
            (
                "gh pr merge https://github.com/acme/app/pull/12",
                "merge",
                "acme/app",
                "12",
                true,
            ),
            (
                "gh api -X PUT repos/acme/app/pulls/12/merge",
                "merge",
                "acme/app",
                "12",
                true,
            ),
            (
                "gh api repos/acme/app/pulls -f head=work/a -f base=main",
                "pr",
                "acme/app",
                "work/a",
                true,
            ),
            ("echo 'gh pr merge 12' | sh", "merge", "?", "12", false),
            ("cargo publish -p thing", "publish", "?", "thing", true),
            ("docker push acme/app:1.2", "publish", "?", "acme/app", true),
            ("gh pr merge 12 --auto", "merge", "?", "12", false),
            ("URL=$(gh pr create --fill)", "pr", "?", "?", false),
            (
                "gh pr create --head \"$(git branch --show-current)\"",
                "pr",
                "?",
                "?",
                true,
            ),
            ("x=`git push origin a`", "push", "origin", "a", false),
            ("git push origin $B", "push", "origin", "*", true),
        ] {
            assert_eq!(
                of(command),
                [(kind, place.into(), what.into(), last)],
                "{command}"
            );
        }
        let two = of("git push origin a && gh pr create");
        assert!(two.len() == 2 && two.iter().all(|d| !d.3), "{two:?}");
        let there = deeds(
            "Bash",
            &json!({ "command": "cd /work/other && git push" }),
            "/w/app",
        );
        assert!(there[0].dir.ends_with("/work/other"), "{there:?}");
        let left = json!({ "command": "gh pr create", "run_in_background": true });
        assert!(!deeds("Bash", &left, "/w")[0].last);
    }

    #[test]
    fn what_only_looks_or_names_it_does_nothing() {
        for command in [
            "git status",
            "git stash push -m x",
            "git push --dry-run",
            "gh pr view 12",
            "gh api repos/acme/app/pulls",
            "git commit -m 'git push origin main'",
            "echo git push",
            "grep -rn 'gh pr create' docs",
            "npm test",
            "terraform plan",
            "gh pr create --help",
            "gh pr create --fill --dry-run",
            "gh pr merge -h",
            "gh pr merge 12 --disable-auto",
            "git push --help",
            "kubectl rollout status deploy/app",
            "kubectl rollout history deploy/app",
            "git commit -m \"$(cat <<'EOF'\nDon't `git push`\nEOF\n)\"",
        ] {
            assert_eq!(of(command), [], "{command}");
        }
    }

    #[test]
    fn a_tool_that_writes_is_one_and_one_that_reads_is_none() {
        let kind = |tool: &str, input: Value| {
            deeds(tool, &input, "/w")
                .first()
                .map(|d| (d.kind, d.what.clone().unwrap_or_default()))
        };
        assert_eq!(
            kind(
                "mcp__github__merge_pull_request",
                json!({ "owner": "acme", "repo": "app", "pull_number": 3 })
            ),
            Some(("merge", "3".into()))
        );
        assert_eq!(
            kind(
                "mcp__github__create_pull_request",
                json!({ "head": "work/a" })
            ),
            Some(("pr", "work/a".into()))
        );
        assert_eq!(
            kind("mcp__chat__send_message", json!({})).unwrap().0,
            "tool"
        );
        for reads in [
            "mcp__chat__read_channel",
            "mcp__x__get_settings",
            "mcp__x__listMergeRequests",
            "mcp__x__pull_request_read",
            "mcp__x__address",
        ] {
            assert_eq!(kind(reads, json!({})), None, "{reads}");
        }
        assert_eq!(kind("mcp__x__updateIssue", json!({})).unwrap().0, "tool");
        // Neither a tool's input nor a deploy's line is kept.
        let secret = json!({ "text": "hunter2" });
        let what = kind("mcp__chat__send_message", secret.clone()).unwrap().1;
        assert!(what.starts_with("mcp__chat__send_message ") && !what.contains("hunter2"));
        assert_eq!(
            Some(what),
            kind("mcp__chat__send_message", secret).map(|k| k.1)
        );
        let deploy = of("helm upgrade app --set password=hunter2");
        assert!(deploy[0].0 == "deploy" && deploy[0].2.starts_with("helm upgrade "));
        assert!(!deploy[0].2.contains("hunter2"));
        assert_eq!(kind("Write", json!({ "file_path": "a" })), None);
    }

    #[test]
    fn the_network_and_other_models_are_seen() {
        let bash = |c: &str| json!({ "command": c });
        assert_eq!(
            network("Bash", &bash("curl -s https://x.example/a")),
            Some(Some("x.example".into()))
        );
        assert_eq!(
            network("WebFetch", &json!({ "url": "https://y.example" })),
            Some(Some("y.example".into()))
        );
        assert_eq!(network("Bash", &bash("echo https://x.example")), None);
        assert!(network("Bash", &bash("x=$(curl https://x.example)")).is_some());
        for c in [
            "claude -p hi",
            "cat a | claude --print",
            "codex exec 'x'",
            "bash -c 'claude -p hi'",
        ] {
            assert!(starts_model("Bash", &bash(c)), "{c}");
        }
        for c in ["claude mcp list", "echo claude -p", "codex --version"] {
            assert!(!starts_model("Bash", &bash(c)), "{c}");
        }
    }
}
