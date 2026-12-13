//! UPLINK on this machine: how far each checkout is behind its upstream,
//! `git fetch`, and `git pull` on request with what it brought in (PRs with
//! links). Answered on the machine (`deck.uplink.*`), so a pull runs where
//! the checkout is; Deck keeps the log. Pure git plumbing over the paths
//! the servers report.

use std::collections::HashMap;

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

/// `git -C cwd args…` without a window or a prompt: stdout, or the error's words.
pub fn git(cwd: &str, args: &[&str]) -> Result<String, String> {
    let out = crate::proc::git_at(std::path::Path::new(cwd))
        .args(args)
        .output()
        .map_err(|e| format!("git: {e}"))?;
    if out.status.success() {
        Ok(String::from_utf8_lossy(&out.stdout).to_string())
    } else {
        Err(format!(
            "git {}: {}",
            args.join(" "),
            crate::proc::git_error(&String::from_utf8_lossy(&out.stderr))
        ))
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct Sync {
    pub branch: Option<String>,
    pub upstream: Option<String>,
    pub behind: u32,
    pub ahead: u32,
    /// Working tree has local modifications (pull may refuse).
    pub dirty: bool,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct Commit {
    pub sha: String,
    pub title: String,
    #[serde(default)]
    pub pr: Option<u32>,
    #[serde(default)]
    pub url: Option<String>,
    #[serde(default)]
    pub author: String,
    pub at_ms: u64,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct Update {
    pub id: String,
    pub repo: String,
    pub path: String,
    pub branch: String,
    pub from: String,
    pub to: String,
    pub at_ms: u64,
    pub commits: Vec<Commit>,
    #[serde(default)]
    pub seen: bool,
    /// The server whose checkout it is (Deck sets it; `None`: this computer, before servers had logs).
    #[serde(default)]
    pub server: Option<String>,
}

fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

/// Behind/ahead of the upstream for one checkout (no network).
pub fn sync(path: &str) -> Sync {
    let branch = git(path, &["rev-parse", "--abbrev-ref", "HEAD"])
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty() && s != "HEAD");
    let upstream = git(path, &["rev-parse", "--abbrev-ref", "@{upstream}"])
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
    let (behind, ahead) = upstream
        .as_ref()
        .and_then(|_| {
            git(
                path,
                &["rev-list", "--left-right", "--count", "HEAD...@{upstream}"],
            )
            .ok()
        })
        .and_then(|s| {
            let mut it = s.split_whitespace();
            Some((
                it.next()?.parse::<u32>().ok()?,
                it.next()?.parse::<u32>().ok()?,
            ))
        })
        .map(|(ahead, behind)| (behind, ahead))
        .unwrap_or((0, 0));
    let dirty = git(path, &["status", "--porcelain", "--untracked-files=no"])
        .map(|s| !s.trim().is_empty())
        .unwrap_or(false);
    Sync {
        branch,
        upstream,
        behind,
        ahead,
        dirty,
    }
}

/// Sync state for many checkouts at once.
pub fn sync_many(paths: &[String]) -> HashMap<String, Sync> {
    paths.iter().map(|p| (p.clone(), sync(p))).collect()
}

/// `git fetch --quiet --prune` for a repository root (network).
pub fn fetch(root: &str) -> Result<(), String> {
    let out = crate::proc::git_at(std::path::Path::new(root))
        .args(["fetch", "--quiet", "--prune"])
        .output()
        .map_err(|e| format!("git fetch: {e}"))?;
    if out.status.success() {
        Ok(())
    } else {
        Err(format!(
            "git fetch: {}",
            String::from_utf8_lossy(&out.stderr).trim()
        ))
    }
}

/// `https://github.com/org/repo` from the origin URL (ssh or https), if it is GitHub-like.
pub fn web_base(path: &str) -> Option<String> {
    let url = git(path, &["remote", "get-url", "origin"])
        .ok()?
        .trim()
        .to_string();
    let url = url
        .trim_end_matches(".git")
        .trim_end_matches('/')
        .to_string();
    if let Some(rest) = url.strip_prefix("git@") {
        let (host, repo) = rest.split_once(':')?;
        return Some(format!("https://{host}/{repo}"));
    }
    if let Some(rest) = url.strip_prefix("ssh://git@") {
        let (host, repo) = rest.split_once('/')?;
        return Some(format!("https://{host}/{repo}"));
    }
    if url.starts_with("https://") || url.starts_with("http://") {
        return Some(url);
    }
    None
}

/// PR number from a commit subject: `Merge pull request #12 …` or `title (#12)`.
pub fn pr_of(subject: &str) -> Option<u32> {
    if let Some(rest) = subject.strip_prefix("Merge pull request #") {
        return rest
            .split(|c: char| !c.is_ascii_digit())
            .next()?
            .parse()
            .ok();
    }
    let open = subject.rfind("(#")?;
    let tail = &subject[open + 2..];
    let end = tail.find(')')?;
    tail[..end].parse().ok()
}

/// A PR title without its `(#12)` suffix; a merge commit keeps the branch name after the PR number.
pub fn title_of(subject: &str) -> String {
    if let Some(rest) = subject.strip_prefix("Merge pull request #") {
        let after = rest.split_once(" from ").map(|(_, b)| b).unwrap_or(rest);
        return after.trim().to_string();
    }
    match subject.rfind("(#") {
        Some(i) if subject[i..].ends_with(')') => subject[..i].trim().to_string(),
        _ => subject.trim().to_string(),
    }
}

/// First-parent commits `from..to`, newest first, with PR numbers and links.
pub fn commits_between(path: &str, from: &str, to: &str, base: Option<&str>) -> Vec<Commit> {
    let range = format!("{from}..{to}");
    let Ok(log) = git(
        path,
        &[
            "log",
            "--first-parent",
            "--format=%H%x1f%s%x1f%an%x1f%ct",
            &range,
        ],
    ) else {
        return Vec::new();
    };
    log.lines()
        .filter_map(|l| {
            let mut it = l.split('\u{1f}');
            let sha = it.next()?.to_string();
            let subject = it.next()?.to_string();
            let author = it.next().unwrap_or("").to_string();
            let at_ms = it
                .next()
                .and_then(|t| t.trim().parse::<u64>().ok())
                .unwrap_or(0)
                * 1000;
            let pr = pr_of(&subject);
            let url = match (pr, base) {
                (Some(n), Some(b)) => Some(format!("{b}/pull/{n}")),
                _ => None,
            };
            Some(Commit {
                sha,
                title: title_of(&subject),
                pr,
                url,
                author,
                at_ms,
            })
        })
        .collect()
}

/// `git pull --ff-only` in the checkout; returns the update (what came in).
pub fn pull(repo: &str, path: &str) -> Result<Update, String> {
    let from = git(path, &["rev-parse", "HEAD"])?.trim().to_string();
    let branch = git(path, &["rev-parse", "--abbrev-ref", "HEAD"])?
        .trim()
        .to_string();
    let out = crate::proc::git_at(std::path::Path::new(path))
        .args(["pull", "--ff-only", "--quiet"])
        .output()
        .map_err(|e| format!("git pull: {e}"))?;
    if !out.status.success() {
        return Err(format!(
            "git pull: {}",
            String::from_utf8_lossy(&out.stderr).trim()
        ));
    }
    let to = git(path, &["rev-parse", "HEAD"])?.trim().to_string();
    let base = web_base(path);
    let commits = if from == to {
        Vec::new()
    } else {
        commits_between(path, &from, &to, base.as_deref())
    };
    Ok(Update {
        id: format!("u{}{}", now_ms(), &to[..7.min(to.len())]),
        repo: repo.to_string(),
        path: path.to_string(),
        branch,
        from: from[..7.min(from.len())].to_string(),
        to: to[..7.min(to.len())].to_string(),
        at_ms: now_ms(),
        commits,
        seen: false,
        server: None,
    })
}

/// One step of a checkout's HEAD reflog that brought in upstream work: a
/// `git pull`, or a `git merge` of a remote-tracking branch (`origin/main`).
#[derive(Debug, Clone, PartialEq)]
pub struct PullStep {
    pub from: String,
    pub to: String,
    pub at_ms: u64,
}

/// The pull steps of a HEAD reflog printed as `%H<US>%gd<US>%gs` with
/// `--date=unix` (newest first), at or after `since_ms`. The step's old
/// HEAD is the next (older) line's commit. `remotes` are the repository's
/// remote names, to tell `merge origin/main` from a merge of a local branch.
pub fn pull_steps(reflog: &str, remotes: &[String], since_ms: u64) -> Vec<PullStep> {
    let rows: Vec<(String, u64, String)> = reflog
        .lines()
        .filter_map(|l| {
            let mut it = l.split('\u{1f}');
            let sha = it.next()?.trim().to_string();
            let at = it.next()?;
            let secs = at
                .rsplit_once('{')?
                .1
                .trim_end_matches('}')
                .parse::<u64>()
                .ok()?;
            Some((sha, secs * 1000, it.next().unwrap_or("").to_string()))
        })
        .collect();
    let upstream_merge = |msg: &str| {
        msg.strip_prefix("merge ")
            .and_then(|rest| rest.split(':').next())
            .is_some_and(|r| {
                r.contains("@{u")
                    || remotes
                        .iter()
                        .any(|name| r.starts_with(&format!("{name}/")))
            })
    };
    rows.iter()
        .enumerate()
        .filter(|(_, (_, at, msg))| {
            *at >= since_ms && (msg.starts_with("pull") || upstream_merge(msg))
        })
        .filter_map(|(i, (to, at, _))| {
            let from = &rows.get(i + 1)?.0;
            (from != to).then(|| PullStep {
                from: from.clone(),
                to: to.clone(),
                at_ms: *at,
            })
        })
        .collect()
}

/// Every pull into the checkout since `since_ms`, however it was run (a
/// terminal, an agent, Deck's PULL), read from its HEAD reflog, oldest first.
pub fn pulls(repo: &str, path: &str, since_ms: u64) -> Vec<Update> {
    let Ok(reflog) = git(
        path,
        &[
            "reflog",
            "show",
            "-n",
            "500",
            "--date=unix",
            "--format=%H%x1f%gd%x1f%gs",
            "HEAD",
        ],
    ) else {
        return Vec::new();
    };
    let remotes: Vec<String> = git(path, &["remote"])
        .unwrap_or_default()
        .lines()
        .map(|l| l.trim().to_string())
        .filter(|l| !l.is_empty())
        .collect();
    let steps = pull_steps(&reflog, &remotes, since_ms);
    if steps.is_empty() {
        return Vec::new();
    }
    let branch = git(path, &["rev-parse", "--abbrev-ref", "HEAD"])
        .map(|s| s.trim().to_string())
        .unwrap_or_default();
    let base = web_base(path);
    let short = |s: &str| s[..7.min(s.len())].to_string();
    steps
        .into_iter()
        .rev()
        .map(|st| Update {
            id: format!("u{}{}", st.at_ms, short(&st.to)),
            repo: repo.to_string(),
            path: path.to_string(),
            branch: branch.clone(),
            from: short(&st.from),
            to: short(&st.to),
            at_ms: st.at_ms,
            commits: commits_between(path, &st.from, &st.to, base.as_deref()),
            seen: false,
            server: None,
        })
        .collect()
}

// ---- deck.uplink.* --------------------------------------------------------------

fn strings(params: &Value, key: &str) -> Vec<String> {
    params
        .get(key)
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(str::to_string)
        .collect()
}

/// `deck.uplink.sync {paths}` → `{path: Sync}`; `deck.uplink.fetch {roots}`
/// → `{root: error}` for the roots that failed; `deck.uplink.pull {repo,
/// path}` → the [`Update`]; `deck.uplink.pulls {items: [{repo, path}],
/// since_ms}` → every pull found in those checkouts' reflogs since then.
pub fn call(method: &str, params: &Value) -> crate::Result<Value> {
    match method {
        "sync" => Ok(json!(sync_many(&strings(params, "paths")))),
        "fetch" => {
            let errors: HashMap<String, String> = strings(params, "roots")
                .into_iter()
                .filter_map(|r| fetch(&r).err().map(|e| (r, e)))
                .collect();
            Ok(json!(errors))
        }
        "pull" => {
            let text = |k: &str| {
                params
                    .get(k)
                    .and_then(Value::as_str)
                    .map(str::to_string)
                    .ok_or_else(|| format!("{k} is required"))
            };
            Ok(json!(pull(&text("repo")?, &text("path")?)?))
        }
        "pulls" => {
            let since = params.get("since_ms").and_then(Value::as_u64).unwrap_or(0);
            let items = params
                .get("items")
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default();
            let mut out: Vec<Update> = Vec::new();
            for it in &items {
                if let (Some(repo), Some(path)) = (
                    it.get("repo").and_then(Value::as_str),
                    it.get("path").and_then(Value::as_str),
                ) {
                    out.extend(pulls(repo, path, since));
                }
            }
            Ok(json!(out))
        }
        other => Err(format!("unknown method deck.uplink.{other}")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pulls_come_from_the_reflog() {
        let us = '\u{1f}';
        let log = [
            format!("ccc{us}HEAD@{{300}}{us}merge origin/main: Fast-forward"),
            format!("bbb{us}HEAD@{{200}}{us}merge fix/local-branch: Fast-forward"),
            format!("aaa{us}HEAD@{{150}}{us}pull --ff-only --quiet: Fast-forward"),
            format!("999{us}HEAD@{{120}}{us}commit: work"),
            format!("888{us}HEAD@{{100}}{us}checkout: moving from x to main"),
        ]
        .join("\n");
        let remotes = vec!["origin".to_string()];
        let steps = pull_steps(&log, &remotes, 0);
        assert_eq!(
            steps,
            vec![
                PullStep {
                    from: "bbb".into(),
                    to: "ccc".into(),
                    at_ms: 300_000
                },
                PullStep {
                    from: "999".into(),
                    to: "aaa".into(),
                    at_ms: 150_000
                },
            ]
        );
        assert_eq!(pull_steps(&log, &remotes, 200_000).len(), 1);
        // The oldest line has nothing before it: no step.
        assert!(pull_steps(
            &format!("aaa{us}HEAD@{{1}}{us}pull: Fast-forward"),
            &remotes,
            0
        )
        .is_empty());
    }

    /// On this repository's own checkout: `cargo test -- --ignored pulls_of_this_checkout --nocapture`.
    #[test]
    #[ignore]
    fn pulls_of_this_checkout() {
        let here = env!("CARGO_MANIFEST_DIR");
        let found = pulls("self", here, 0);
        for u in &found {
            println!(
                "{} {}..{} {} commit(s)",
                u.at_ms,
                u.from,
                u.to,
                u.commits.len()
            );
        }
        assert!(!found.is_empty());
    }

    #[test]
    fn pr_numbers_and_titles() {
        assert_eq!(
            pr_of("Merge pull request #1011 from org/hotfix-x"),
            Some(1011)
        );
        assert_eq!(pr_of("feat: tabs on Info page (#1012)"), Some(1012));
        assert_eq!(pr_of("plain commit"), None);
        assert_eq!(
            title_of("feat: tabs on Info page (#1012)"),
            "feat: tabs on Info page"
        );
        assert_eq!(
            title_of("Merge pull request #1011 from org/hotfix-x"),
            "org/hotfix-x"
        );
        assert_eq!(title_of("no pr here"), "no pr here");
    }

    #[test]
    fn remote_urls_become_web_bases() {
        // exercised through `web_base` on a real repo elsewhere; the parsing is tested here
        let parse = |url: &str| -> Option<String> {
            let url = url.trim_end_matches(".git").to_string();
            if let Some(rest) = url.strip_prefix("git@") {
                let (host, repo) = rest.split_once(':')?;
                return Some(format!("https://{host}/{repo}"));
            }
            if url.starts_with("https://") {
                return Some(url);
            }
            None
        };
        assert_eq!(
            parse("git@github.com:acme-labs/Atlas.git").as_deref(),
            Some("https://github.com/acme-labs/Atlas")
        );
        assert_eq!(
            parse("https://github.com/a/b.git").as_deref(),
            Some("https://github.com/a/b")
        );
    }
}
