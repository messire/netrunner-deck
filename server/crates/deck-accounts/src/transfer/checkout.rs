//! What git knows of a repository's checkouts, and what in them only this
//! machine has. Questions to git and the disk; what follows from the answers is
//! for the export, the import and the removal to say.

use std::path::Path;

use super::io_err;
use crate::proc::{git_in, git_text};

#[derive(Debug, Clone, PartialEq)]
pub struct Worktree {
    pub path: String,
    pub branch: Option<String>,
    /// Its commit; `None` before the first one.
    pub head: Option<String>,
    /// The main entry of a bare repository: git's own folder, no checkout.
    pub bare: bool,
}

/// `git worktree list --porcelain`: the main checkout first.
pub fn parse_worktrees(porcelain: &str) -> Vec<Worktree> {
    let mut out = Vec::new();
    for block in porcelain.split("\n\n") {
        let mut path = None;
        let mut branch = None;
        let mut head = None;
        let mut bare = false;
        for line in block.lines() {
            if let Some(p) = line.strip_prefix("worktree ") {
                path = Some(p.to_string());
            } else if let Some(b) = line.strip_prefix("branch ") {
                branch = Some(b.strip_prefix("refs/heads/").unwrap_or(b).to_string());
            } else if let Some(h) = line.strip_prefix("HEAD ") {
                head = h.bytes().any(|b| b != b'0').then(|| h.to_string());
            } else if line == "bare" {
                bare = true;
            }
        }
        if let Some(path) = path {
            out.push(Worktree {
                path,
                branch,
                head,
                bare,
            });
        }
    }
    out
}

/// The worktrees a transfer takes: on a branch, still on disk and not a
/// scratch checkout under the temp dir (an agent's throwaway worktree that
/// no session shows) unless the repository itself lives there. The others
/// are left out and named in the second list.
pub fn transferable(
    list: Vec<Worktree>,
    main: &str,
    temp: &Path,
    exists: impl Fn(&str) -> bool,
) -> (Vec<Worktree>, Vec<String>) {
    let temp = temp.to_string_lossy().replace('\\', "/").to_lowercase();
    let temp = temp.trim_end_matches('/');
    let in_temp = |p: &str| {
        let p = p.replace('\\', "/").to_lowercase();
        !temp.is_empty() && (p == temp || p.starts_with(&format!("{temp}/")))
    };
    let scratch = |p: &str| in_temp(p) && !in_temp(main);
    let mut keep = Vec::new();
    let mut skipped = Vec::new();
    for wt in list {
        if wt.branch.is_some() && exists(&wt.path) && !scratch(&wt.path) {
            keep.push(wt);
        } else {
            skipped.push(wt.path);
        }
    }
    (keep, skipped)
}

pub(super) fn same_path(a: &str, b: &str) -> bool {
    let norm = |s: &str| {
        let s = s.trim_start_matches(r"\\?\").replace('\\', "/");
        let s = s.trim_end_matches('/').to_string();
        if cfg!(windows) {
            s.to_lowercase()
        } else {
            s
        }
    };
    norm(a) == norm(b)
}

fn nul_list(out: &[u8]) -> Vec<String> {
    out.split(|b| *b == 0)
        .filter(|s| !s.is_empty())
        .map(|s| String::from_utf8_lossy(s).into_owned())
        .collect()
}

/// What git would lose with the folder, ignored files aside: the untracked
/// ones, before a first commit also the staged ones.
pub(super) fn own_files(dir: &Path, has_commits: bool) -> crate::Result<Vec<String>> {
    let mut args = vec!["ls-files", "--others", "--exclude-standard", "-z"];
    if !has_commits {
        args.push("--cached");
    }
    Ok(nul_list(&git_in(dir, &args)?.stdout))
}

/// The repository's own harness where it is ignored: it comes along even so.
pub(super) fn harness_files(dir: &Path) -> Vec<String> {
    git_in(
        dir,
        &[
            "ls-files",
            "--others",
            "--ignored",
            "--exclude-standard",
            "-z",
            "--",
            ".claude",
            "CLAUDE.md",
            "CLAUDE.local.md",
        ],
    )
    .map(|o| nul_list(&o.stdout))
    .unwrap_or_default()
}

/// `git diff --binary HEAD` of a worktree.
pub(super) fn uncommitted(wt: &Worktree) -> crate::Result<Vec<u8>> {
    if wt.head.is_none() {
        return Ok(Vec::new());
    }
    Ok(git_in(Path::new(&wt.path), &["diff", "--binary", "HEAD"])?.stdout)
}

/// Files whose staged content is neither in the last commit nor on disk.
/// (Of an unfinished merge the sides are in their commits.)
pub(super) fn only_staged(dir: &Path) -> crate::Result<Vec<String>> {
    let names = |more: &[&str]| -> crate::Result<Vec<String>> {
        let diff = [
            "diff",
            "--name-only",
            "--no-renames",
            "--ignore-submodules=all",
            "-z",
        ];
        Ok(nul_list(&git_in(dir, &[&diff[..], more].concat())?.stdout))
    };
    let staged = names(&["--cached", "--diff-filter=du"])?;
    if staged.is_empty() {
        return Ok(staged);
    }
    let on_disk = names(&[])?;
    Ok(staged.into_iter().filter(|f| on_disk.contains(f)).collect())
}

/// Edited files that no `git diff` shows: they are flagged as skip-worktree or
/// assume-unchanged. One that is not on disk (a sparse checkout) has no edit.
pub(super) fn unseen_edits(dir: &Path) -> crate::Result<Vec<String>> {
    let mut out = Vec::new();
    // `<tag> <mode> <id> <stage>\t<path>`; a small letter: assume-unchanged.
    for line in nul_list(&git_in(dir, &["ls-files", "-v", "-s", "-z"])?.stdout) {
        if !line.starts_with(|c: char| c == 'S' || c.is_ascii_lowercase()) {
            continue;
        }
        let Some((entry, path)) = line.split_once('\t') else {
            continue;
        };
        let entry: Vec<&str> = entry.split(' ').collect();
        let (Some(mode), Some(id)) = (entry.get(1), entry.get(2)) else {
            continue;
        };
        let at = dir.join(path);
        let same = match std::fs::symlink_metadata(&at) {
            Err(_) => true,
            Ok(m) if m.is_dir() => *mode == "160000",
            Ok(m) if m.is_symlink() => {
                let link = std::fs::read_link(&at).map_err(io_err(at.display()))?;
                *mode == "120000"
                    && git_in(dir, &["cat-file", "blob", id])?.stdout
                        == link.to_string_lossy().as_bytes()
            }
            // With the filters of this path, as git would add it.
            Ok(_) => git_text(dir, &["hash-object", "--", path])? == *id,
        };
        if !same {
            out.push(path.to_string());
        }
    }
    Ok(out)
}

/// Submodules with something only they have: a change, a commit that no
/// remote has, a stash. A clean one is fetched again on the target.
pub(super) fn own_submodules(dir: &Path) -> crate::Result<Vec<String>> {
    let staged = nul_list(&git_in(dir, &["ls-files", "--stage", "-z"])?.stdout);
    let mut out = Vec::new();
    for line in staged.iter().filter(|l| l.starts_with("160000 ")) {
        let Some((_, path)) = line.split_once('\t') else {
            continue;
        };
        let sub = dir.join(path);
        if !sub.join(".git").exists() {
            continue;
        }
        let diff = [
            "diff",
            "--name-only",
            "--ignore-submodules=none",
            "HEAD",
            "--",
        ];
        let changed = !git_text(dir, &[&diff[..], &[path]].concat())?.is_empty();
        let unsent = [
            "rev-list",
            "-n1",
            "HEAD",
            "--branches",
            "--not",
            "--remotes",
        ];
        if changed
            || !unseen_edits(&sub)?.is_empty()
            || !git_text(&sub, &unsent)?.is_empty()
            || git_in(&sub, &["rev-parse", "--verify", "-q", "refs/stash"]).is_ok()
        {
            out.push(format!("the submodule {}", sub.display()));
        }
    }
    Ok(out)
}

/// What git itself keeps at the top of its folder.
pub(super) fn gits_own(name: &str) -> bool {
    let known = [
        "branches",
        "config",
        "config.worktree",
        "description",
        "gc.log",
        "gc.pid",
        "hooks",
        "index",
        "info",
        "lfs",
        "logs",
        "modules",
        "objects",
        "packed-refs",
        "refs",
        "reftable",
        "rr-cache",
        "shallow",
        "worktrees",
    ];
    known.contains(&name) || name.chars().all(|c| c.is_ascii_uppercase() || c == '_')
}

/// The first file here that Git LFS keeps: of these the repository has pointers alone.
pub(super) fn first_lfs_file(dir: &Path) -> crate::Result<Option<String>> {
    let lfs = ["ls-files", "-z", "--", ":(attr:filter=lfs)"];
    Ok(nul_list(&git_in(dir, &lfs)?.stdout).into_iter().next())
}
