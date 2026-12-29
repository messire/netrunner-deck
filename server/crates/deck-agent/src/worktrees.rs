//! What `work start --worktree` makes for a worker, and what `work clean` may
//! not remove. `git` is run by the caller.

use std::path::Path;

use serde_json::Value;

use crate::work::worktree_branch;

/// Runs git in a folder: what it printed, or why it failed.
pub type Git<'a> = &'a dyn Fn(&str, &[&str]) -> Result<String, String>;

pub const NOTHING: &str =
    "Nothing was started (a session asked for with --worktree never runs in the shared folder).";

/// The worktree to make.
#[derive(Debug, PartialEq, Eq)]
pub struct Plan {
    pub repo: String,
    /// The commit `cwd` is at.
    pub base: String,
    pub branch: String,
}

/// Looks only. An error is for the caller, who opens nothing then.
pub fn plan(
    cwd: &str,
    owner: Option<&str>,
    key: Option<&str>,
    now_ms: u64,
    git: Git,
) -> Result<Plan, String> {
    let repo = git(cwd, &["rev-parse", "--show-toplevel"])
        .map_err(|e| format!("--worktree needs a git repository at {cwd}: {e}. {NOTHING}"))?;
    let base = git(cwd, &["rev-parse", "HEAD"]).map_err(|e| {
        format!("--worktree needs a commit to start from in {repo}: {e}. {NOTHING}")
    })?;
    let branch = worktree_branch(owner, key, now_ms, |b| {
        let name = format!("refs/heads/{b}");
        git(&repo, &["show-ref", "--verify", "--quiet", &name]).is_ok()
    });
    Ok(Plan { repo, base, branch })
}

/// Why this worktree must stay, if it must: work in it that exists nowhere
/// else.
pub fn holds_work(w: &Value, git: Git) -> Option<String> {
    let path = w["path"].as_str().unwrap_or_default();
    let repo = w["repo"].as_str().unwrap_or_default();
    let branch = w["branch"].as_str().unwrap_or_default();
    if Path::new(path).exists() {
        match git(path, &["status", "--porcelain", "--untracked-files=all"]) {
            Ok(out) if out.is_empty() => {}
            Ok(out) => {
                return Some(format!(
                    "{} uncommitted change(s) in {path}",
                    out.lines().count()
                ))
            }
            Err(e) => return Some(format!("its state could not be read: {e}")),
        }
    }
    // What must not be lost: the branch, and what the worktree has checked
    // out (a worker may have committed on a detached HEAD or another branch
    // of its own making).
    let own = format!("refs/heads/{branch}");
    let mut tips: Vec<String> = Vec::new();
    if git(repo, &["show-ref", "--verify", "--quiet", &own]).is_ok() {
        tips.push(own.clone());
    }
    if Path::new(path).exists() {
        match git(path, &["rev-parse", "HEAD"]) {
            Ok(head) if !head.is_empty() => tips.push(head),
            Ok(_) => {}
            Err(e) => return Some(format!("its checked-out commit could not be read: {e}")),
        }
    }
    if tips.is_empty() {
        return None;
    }
    let refs = match git(
        repo,
        &[
            "for-each-ref",
            "--format=%(refname)",
            "refs/heads",
            "refs/remotes",
        ],
    ) {
        Ok(refs) => refs,
        Err(e) => return Some(format!("its branches could not be read: {e}")),
    };
    let mut args = vec!["rev-list", "--count"];
    args.extend(tips.iter().map(String::as_str));
    args.push("--not");
    args.extend(refs.lines().filter(|r| *r != own));
    match git(repo, &args).map(|n| n.parse::<u64>()) {
        Ok(Ok(0)) => None,
        Ok(Ok(n)) => Some(format!(
            "{n} commit(s) exist only in this worktree (branch {branch} or its checked-out commit): merge or push them first"
        )),
        _ => Some(format!(
            "the commits of branch {branch} could not be counted"
        )),
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use serde_json::json;

    use super::*;

    fn git(dir: &str, args: &[&str]) -> Result<String, String> {
        let output = std::process::Command::new("git")
            .args(["-c", "user.name=t", "-c", "user.email=t@t"])
            .args(["-c", "core.autocrlf=false", "-C", dir])
            .args(args)
            // Not the repository of whoever runs the tests.
            .env("GIT_CEILING_DIRECTORIES", std::env::temp_dir())
            .env_remove("GIT_DIR")
            .env_remove("GIT_WORK_TREE")
            .env_remove("GIT_INDEX_FILE")
            .output()
            .map_err(|e| e.to_string())?;
        let text = |bytes: &[u8]| String::from_utf8_lossy(bytes).trim().to_string();
        match output.status.success() {
            true => Ok(text(&output.stdout)),
            false => Err(text(&output.stderr)),
        }
    }

    struct Temp(PathBuf);
    impl Temp {
        fn new(name: &str) -> Temp {
            let name = format!("deck-worktrees-{name}-{}", std::process::id());
            let dir = std::env::temp_dir().join(name);
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(dir.join("repo")).unwrap();
            Temp(dir)
        }
        fn at(&self, name: &str) -> String {
            self.0.join(name).to_string_lossy().into_owned()
        }
        /// With one commit that has the file `shared`.
        fn repo(&self) -> String {
            let repo = self.at("repo");
            git(&repo, &["init", "-q", "-b", "main"]).unwrap();
            commit(&repo, "shared", "of the parent\n");
            repo
        }
        /// A worker's worktree, as the server makes it.
        fn worker(&self, repo: &str, key: &str) -> Value {
            let p = plan(repo, Some("w1:p1"), Some(key), 0, &git).unwrap();
            let path = self.at(key);
            git(
                &p.repo,
                &["worktree", "add", "-q", "-b", &p.branch, &path, &p.base],
            )
            .unwrap();
            json!({ "path": path, "repo": p.repo, "branch": p.branch, "base": p.base })
        }
    }
    impl Drop for Temp {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn write(dir: &str, file: &str, text: &str) {
        std::fs::write(Path::new(dir).join(file), text).unwrap();
    }

    fn commit(dir: &str, file: &str, text: &str) {
        write(dir, file, text);
        git(dir, &["add", "-A"]).unwrap();
        git(dir, &["commit", "-q", "-m", file]).unwrap();
    }

    #[test]
    fn a_worktree_is_not_removed_while_work_is_only_there() {
        let temp = Temp::new("clean");
        let repo = temp.repo();
        let w = temp.worker(&repo, "a");
        let path = w["path"].as_str().unwrap();
        let why = || holds_work(&w, &git).unwrap_or_default();
        assert_eq!(why(), "");
        write(path, "new", "x");
        assert!(why().contains("1 uncommitted change"), "{}", why());
        commit(path, "new", "x");
        assert!(why().contains("1 commit(s) exist only"), "{}", why());
        // Its folder is gone, its branch is not.
        let mut gone = w.clone();
        gone["path"] = json!(temp.at("nowhere"));
        assert!(holds_work(&gone, &git).is_some());
        git(&repo, &["merge", "-q", w["branch"].as_str().unwrap()]).unwrap();
        assert_eq!(why(), "", "merged");
        // Committed on no branch at all.
        git(path, &["checkout", "-q", "--detach"]).unwrap();
        commit(path, "loose", "x");
        assert!(why().contains("1 commit(s) exist only"), "{}", why());
        git(
            &repo,
            &[
                "branch",
                "kept",
                &git(path, &["rev-parse", "HEAD"]).unwrap(),
            ],
        )
        .unwrap();
        assert_eq!(why(), "", "another branch has it");
        // What cannot be read is not removed.
        let mut broken = w.clone();
        broken["repo"] = json!(temp.at("nowhere"));
        assert!(holds_work(&broken, &git).is_some());
    }

    #[test]
    fn outside_git_nothing_is_started_and_the_reason_is_said() {
        let temp = Temp::new("outside");
        let dir = temp.at("repo");
        let why = plan(&dir, Some("w1:p1"), Some("a"), 0, &git).unwrap_err();
        assert!(
            why.contains("needs a git repository") && why.contains(NOTHING),
            "{why}"
        );
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 0);
        // One without a commit.
        git(&dir, &["init", "-q", "-b", "main"]).unwrap();
        let why = plan(&dir, Some("w1:p1"), Some("a"), 0, &git).unwrap_err();
        assert!(
            why.contains("needs a commit") && why.contains(NOTHING),
            "{why}"
        );
    }

    #[test]
    fn two_workers_change_one_file_and_the_parents_checkout_stays() {
        let temp = Temp::new("two");
        let repo = temp.repo();
        write(&repo, "shared", "not committed yet\n");
        let state = || {
            let of = |args: &[&str]| git(&repo, args).unwrap();
            let file = std::fs::read_to_string(Path::new(&repo).join("shared")).unwrap();
            (
                file,
                of(&["status", "--porcelain"]),
                of(&["ls-files", "-s"]),
                of(&["rev-parse", "HEAD"]),
            )
        };
        let before = state();
        let (a, b) = (temp.worker(&repo, "a"), temp.worker(&repo, "b"));
        assert_ne!(a["branch"], b["branch"]);
        for (w, text) in [(&a, "of a\n"), (&b, "of b\n")] {
            commit(w["path"].as_str().unwrap(), "shared", text);
        }
        for (w, text) in [(&a, "of a"), (&b, "of b")] {
            let its = format!("{}:shared", w["branch"].as_str().unwrap());
            assert_eq!(git(&repo, &["show", &its]).unwrap(), text);
            let path = Path::new(w["path"].as_str().unwrap()).join("shared");
            assert_eq!(std::fs::read_to_string(path).unwrap().trim(), text);
        }
        assert_eq!(state(), before);
        // The same key again, while its branch is there: another branch.
        let again = plan(&repo, Some("w1:p1"), Some("a"), 0, &git).unwrap();
        assert_ne!(a["branch"], json!(again.branch));
    }
}
