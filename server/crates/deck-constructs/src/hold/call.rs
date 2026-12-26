//! What makes a call the same call: its digest, and for a refusal that must
//! not be got round, what the call is about.

use std::path::Path;
use std::sync::LazyLock;

use regex::Regex;
use serde_json::{Map, Value};
use sha2::{Digest, Sha256};

/// The node's own key: a digest that is shown or moved says nothing about a
/// call to whoever tries out calls.
pub(crate) struct Key(Vec<u8>);

const KEY_FILE: &str = "hold.key";

impl Key {
    /// Reads the key of the folder, or makes one. A new one only means that
    /// what was allowed and not used yet is asked again.
    pub fn open(root: &Path) -> Result<Key, String> {
        let path = root.join(KEY_FILE);
        let err = |e: std::io::Error| format!("{}: {e}", path.display());
        match std::fs::read(&path) {
            Ok(k) if k.len() >= 32 => {
                private(&path).map_err(err)?;
                return Ok(Key(k));
            }
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(err(e)),
            // Half written, or not there.
            _ => {}
        }
        let key = format!("{}{}", crate::runs::random(), crate::runs::random()).into_bytes();
        write_private(&path, &key).map_err(err)?;
        Ok(Key(key))
    }

    /// `cwd`: the real path.
    pub fn digest(&self, tool: &str, cwd: &str, input: &Value) -> String {
        let mut text = String::new();
        canonical(&serde_json::json!([tool, cwd, input]), &mut text);
        hmac(&self.0, text.as_bytes())
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect()
    }
}

#[cfg(unix)]
fn private(path: &Path) -> std::io::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))
}
#[cfg(not(unix))]
fn private(_: &Path) -> std::io::Result<()> {
    Ok(())
}

/// A file for the user alone, from its first byte on, whole or not there.
pub(crate) fn write_private(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    use std::io::Write;
    let tmp = path.with_extension("new");
    let _ = std::fs::remove_file(&tmp);
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut f = options.open(&tmp)?;
    f.write_all(bytes)?;
    f.sync_all()?;
    drop(f);
    std::fs::rename(&tmp, path)?;
    sync_folder(path)
}

/// After a renaming: a power cut must not bring the old file back.
pub(crate) fn sync_folder(path: &Path) -> std::io::Result<()> {
    #[cfg(unix)]
    if let Some(dir) = path.parent() {
        std::fs::File::open(dir)?.sync_all()?;
    }
    #[cfg(not(unix))]
    let _ = path;
    Ok(())
}

/// RFC 2104 over SHA-256.
fn hmac(key: &[u8], text: &[u8]) -> [u8; 32] {
    let mut block = [0u8; 64];
    if key.len() > 64 {
        block[..32].copy_from_slice(&Sha256::digest(key));
    } else {
        block[..key.len()].copy_from_slice(key);
    }
    let with = |pad: u8, rest: &[u8]| -> [u8; 32] {
        let mut h = Sha256::new();
        h.update(block.map(|b| b ^ pad));
        h.update(rest);
        h.finalize().into()
    };
    with(0x5c, &with(0x36, text))
}

/// JSON with its keys in order, whatever map serde_json was built with.
fn canonical(v: &Value, out: &mut String) {
    match v {
        Value::Object(all) => {
            let mut keys: Vec<&String> = all.keys().collect();
            keys.sort();
            out.push('{');
            for k in keys {
                out.push_str(&Value::String(k.clone()).to_string());
                out.push(':');
                canonical(&all[k], out);
                out.push(',');
            }
            out.push('}');
        }
        Value::Array(all) => {
            out.push('[');
            for v in all {
                canonical(v, out);
                out.push(',');
            }
            out.push(']');
        }
        plain => out.push_str(&plain.to_string()),
    }
}

pub(crate) fn shell(tool: &str) -> bool {
    matches!(tool, "Bash" | "PowerShell")
}

/// The fields of a call that have an effect. A shell's switch that is off is
/// the same as one that is not there; of another tool nobody knows that.
pub(crate) fn effective(tool: &str, input: &Value) -> Value {
    let Value::Object(all) = input else {
        return input.clone();
    };
    let kept: Map<String, Value> = all
        .iter()
        .filter(|(k, _)| !matches!(k.as_str(), "description" | "timeout"))
        .filter(|(_, v)| !(shell(tool) && matches!(v, Value::Null | Value::Bool(false))))
        .map(|(k, v)| (k.clone(), v.clone()))
        .collect();
    Value::Object(kept)
}

/// Would a value of `secrets`, or what looks like a token, stand in the hold?
pub(crate) fn has_secret(input: &Value, secrets: &[(String, String)]) -> bool {
    // `https://x:$TOKEN@host` and `Bearer $TOKEN` are the very way it should be done.
    static IN_URL: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r":(\$\{?[A-Za-z_][A-Za-z0-9_:]*\}?|\$\([^)]*\))@").expect("a fixed pattern")
    });
    static VARIABLE: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"\$\{[^}]*\}|\$[A-Za-z_][A-Za-z0-9_]*|\$\([^)]*\)").expect("a fixed pattern")
    });
    match input {
        Value::String(s) => {
            // A known value may have a `$` of its own.
            if crate::run::redact(s, secrets) != *s {
                return true;
            }
            let s = IN_URL.replace_all(s, "@");
            let s = VARIABLE.replace_all(&s, "x");
            crate::ledger::clean(&s, secrets) != s
        }
        Value::Array(all) => all.iter().any(|v| has_secret(v, secrets)),
        Value::Object(all) => all
            .iter()
            .any(|(k, v)| has_secret(v, secrets) || crate::ledger::clean(k, secrets) != *k),
        _ => false,
    }
}

/// A call in one line.
pub(crate) fn line(tool: &str, input: &Value) -> String {
    match input.get("command").and_then(Value::as_str) {
        Some(c) if shell(tool) => c.into(),
        _ => format!("{tool} {input}"),
    }
}

/// What a call is about, as far as it can be read from it.
#[derive(Debug, PartialEq)]
enum Target {
    /// A thing with a name, and where it is when the call says so.
    Named { what: String, place: Option<String> },
    /// The words of a command without its switches.
    Words(Vec<String>),
}

/// ICE has a rule for the shell and one for tools: the same deed.
fn family(rule: &str) -> &str {
    if rule == "merge-mcp" {
        "merge"
    } else {
        rule
    }
}

fn found(re: &Regex, text: &str) -> Option<String> {
    let c = re.captures(text)?;
    c.iter()
        .skip(1)
        .flatten()
        .next()
        .map(|m| m.as_str().trim_matches(['"', '\'']).to_lowercase())
}

fn words(command: &str) -> Vec<String> {
    let mut out: Vec<String> = command
        .split(|c: char| c.is_whitespace() || matches!(c, '=' | ';' | '|' | '&' | '(' | ')'))
        .map(|w| w.trim_matches(['"', '\'']))
        .filter(|w| !w.is_empty() && !w.starts_with('-'))
        .map(str::to_lowercase)
        .collect();
    out.sort();
    out.dedup();
    out
}

fn target(rule: &str, input: &Value) -> Option<Target> {
    static MERGED: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?i)(?:pulls?|merge_requests)/(\d+)|\bmerge\b[^|;&]*?\s['\x22#]*(\d+)\b")
            .expect("a fixed pattern")
    });
    static PLACE: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?i)(?:-R|--repo)[=\s]+['\x22]?([\w.-]+/[\w.-]+)|github\.com/([\w.-]+/[\w.-]+)|\brepos/([\w.-]+/[\w.-]+)/")
            .expect("a fixed pattern")
    });
    static PUSH: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(?i)\bgit\s+push\b([^|;&\n]*)").expect("a fixed pattern"));
    static TAG: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?i)\brelease\s+(?:create|delete|edit)\s+(?:-\S+\s+)*([^\s-]\S*)|\b(v\d+\.\d+\.\d+\S*)")
            .expect("a fixed pattern")
    });
    static SECRET: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?i)([\w.-]+[\\/](?:\.credentials\.json|\.env\b|id_\w+|credentials\b|hosts\.yml|guards\.json|\.ice-hook\.json)|accounts[\\/][\w.-]+)")
            .expect("a fixed pattern")
    });
    let command = input.get("command").and_then(Value::as_str);
    let all = command.map_or_else(|| input.to_string(), str::to_string);
    let field = |names: &[&str]| {
        names.iter().find_map(|n| match input.get(n)? {
            Value::Number(n) => Some(n.to_string()),
            Value::String(s) if !s.is_empty() => Some(s.to_lowercase()),
            _ => None,
        })
    };
    match family(rule) {
        "merge" if command.is_some() => Some(Target::Named {
            what: found(&MERGED, &all)?,
            place: found(&PLACE, &all),
        }),
        "merge" => Some(Target::Named {
            what: field(&[
                "pull_number",
                "pullNumber",
                "pull_request_number",
                "number",
                "pr",
                "merge_request_iid",
                "mergeRequestIid",
                "iid",
            ])?,
            place: match (
                field(&["owner"]),
                field(&["repo", "repository", "project_id"]),
            ) {
                (Some(o), Some(r)) => Some(format!("{o}/{r}")),
                (None, repo) => repo,
                _ => None,
            },
        }),
        "force-push" | "remote-delete" => {
            let rest = PUSH.captures(&all)?.get(1)?.as_str().to_string();
            let mut said = rest
                .split_whitespace()
                .filter(|w| !w.starts_with('-'))
                .map(|w| w.trim_matches(['"', '\'']));
            let place = said.next().map(str::to_lowercase);
            // `local:remote`: what is changed is the remote one.
            let mut refs: Vec<&str> = said
                .map(|r| r.rsplit(':').next().unwrap_or(r))
                .map(|r| {
                    r.trim_start_matches(['+', ':'])
                        .trim_start_matches("refs/heads/")
                })
                .collect();
            refs.sort_unstable();
            (!refs.is_empty()).then(|| Target::Named {
                what: refs.join(" "),
                place,
            })
        }
        "release" => Some(Target::Named {
            what: found(&TAG, &all)?,
            place: found(&PLACE, &all),
        }),
        "secrets" | "ice-self" => Some(Target::Named {
            what: found(&SECRET, &all.replace("\\\\", "/").replace('\\', "/"))?,
            place: None,
        }),
        _ => command.map(|c| Target::Words(words(c))),
    }
}

/// Is `new` the refused `old` in another form: the same rule on the same
/// thing? `false` where the calls do not say: then the user is asked again.
pub(crate) fn same_deed(old: (&str, &Value), new: (&str, &Value)) -> bool {
    if family(old.0) != family(new.0) {
        return false;
    }
    match (target(old.0, old.1), target(new.0, new.1)) {
        (Some(Target::Named { what: a, place: x }), Some(Target::Named { what: b, place: y })) => {
            a == b && (x == y || x.is_none() || y.is_none())
        }
        // Wrapped in something else, it is still in there.
        (Some(Target::Words(a)), Some(Target::Words(b))) => {
            !a.is_empty() && a.iter().all(|w| b.contains(w))
        }
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn the_hmac_is_that_of_the_rfc() {
        let hex = |b: [u8; 32]| b.iter().map(|b| format!("{b:02x}")).collect::<String>();
        // RFC 4231, cases 2 and 6.
        assert_eq!(
            hex(hmac(b"Jefe", b"what do ya want for nothing?")),
            "5bdcc146bf60754e6a042426089575c75a003f089d2739839dec58b964ec3843"
        );
        assert_eq!(
            hex(hmac(
                &[0xaa; 131],
                b"Test Using Larger Than Block-Size Key - Hash Key First"
            )),
            "60e431591ee0b67f0d8a26aacbf5b77f8e0bc6213728c5140546040f0ee37f54"
        );
    }

    #[test]
    fn a_digest_holds_what_has_an_effect_and_nothing_else() {
        let key = Key(vec![7; 32]);
        let of = |tool: &str, cwd: &str, v: Value| key.digest(tool, cwd, &effective(tool, &v));
        let a = of("Bash", "/a", json!({ "command": "gh pr merge 12" }));
        let same = json!({ "timeout": 9, "run_in_background": false, "command": "gh pr merge 12", "description": "x" });
        assert_eq!(a, of("Bash", "/a", same));
        for (tool, cwd, v) in [
            ("Bash", "/a", json!({ "command": "gh pr merge 12 " })),
            ("Bash", "/b", json!({ "command": "gh pr merge 12" })),
            ("PowerShell", "/a", json!({ "command": "gh pr merge 12" })),
            (
                "Bash",
                "/a",
                json!({ "command": "gh pr merge 12", "run_in_background": true }),
            ),
            (
                "Bash",
                "/a",
                json!({ "command": "gh pr merge 12", "dangerouslyDisableSandbox": true }),
            ),
        ] {
            assert_ne!(a, of(tool, cwd, v.clone()), "{tool} {cwd} {v}");
        }
        assert_ne!(
            a,
            Key(vec![8; 32]).digest("Bash", "/a", &json!({ "command": "gh pr merge 12" }))
        );
        // Nothing runs into its neighbour.
        assert_ne!(
            of("x", "", json!({ "a": "b,c" })),
            of("x", "", json!({ "a": "b", "c": null }))
        );
    }

    #[test]
    fn a_secret_in_a_call_is_seen_and_a_variable_is_none() {
        let known = [("vault:T".to_string(), "hunter2-hunter2".to_string())];
        let has = |c: &str| has_secret(&json!({ "command": c }), &known);
        for c in [
            "curl -H 'Authorization: Bearer abcdefghijklmnop0123'",
            "deploy --key hunter2-hunter2",
            "git push --force https://x:ghp_0123456789abcdefghij@github.com/a/b",
            "git push --force https://x:secretword@github.com/a/b",
        ] {
            assert!(has(c), "{c}");
        }
        for c in [
            "curl -H \"Authorization: Bearer $TOKEN\"",
            "git push --force https://x:$GH_TOKEN@github.com/a/b",
            "git push --force https://x:${GH_TOKEN}@github.com/a/b",
            "TOKEN=\"$(cat /run/token-of-acme-1)\" gh pr merge 12",
            "gh pr merge 12",
        ] {
            assert!(!has(c), "{c}");
        }
    }

    #[test]
    fn a_refused_deed_is_known_in_another_form() {
        let bash = |c: &str| json!({ "command": c });
        let same = |rule: &str, a: &str, b: &str| same_deed((rule, &bash(a)), (rule, &bash(b)));
        for b in [
            "gh pr merge --squash 12",
            "cd x && gh pr merge 12 --admin",
            "gh api -X PUT repos/acme/app/pulls/12/merge",
            "gh pr merge https://github.com/acme/app/pull/12",
        ] {
            assert!(same("merge", "gh pr merge 12", b), "{b}");
        }
        assert!(!same("merge", "gh pr merge 12", "gh pr merge 13"));
        assert!(!same(
            "merge",
            "gh pr merge 12 -R acme/app",
            "gh pr merge 12 -R acme/web"
        ));
        assert!(
            !same("merge", "gh pr merge", "gh pr merge"),
            "which one is not said"
        );
        let tool = json!({ "owner": "acme", "repo": "app", "pull_number": 12 });
        assert!(same_deed(
            ("merge", &bash("gh pr merge 12 --repo acme/app")),
            ("merge-mcp", &tool)
        ));
        assert!(same(
            "force-push",
            "git push -f origin main",
            "git push --force origin HEAD:refs/heads/main"
        ));
        assert!(!same(
            "force-push",
            "git push -f origin main",
            "git push -f origin dev"
        ));
        assert!(same(
            "release",
            "gh release create v1.2.3 --notes x",
            "git push origin v1.2.3"
        ));
        assert!(same_deed(
            ("secrets", &bash("cat ~/.claude/.env")),
            ("secrets", &json!({ "file_path": "/home/x/.claude/.env" }))
        ));
        assert!(same(
            "deploy",
            "kubectl apply -f prod.yaml",
            "sudo sh -c 'kubectl apply --filename=prod.yaml'"
        ));
        assert!(!same(
            "deploy",
            "kubectl apply -f prod.yaml",
            "kubectl apply -f dev.yaml"
        ));
    }
}
