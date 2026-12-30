//! What a move deletes on its source, and what has to be true before.
//!
//! [`before_move`] is asked by the export, [`Cleared`] is the only way to the
//! deletion: [`Cleared::check`] makes every check, [`Cleared::remove`] uses the
//! answer up. Nothing of it is kept between two requests: the second one looks
//! again and compares with the fingerprint that the first one gave out.
//!
//! What this cannot promise: nothing is locked. What another program writes
//! after its part has been looked at goes with the folder, or is part of what
//! was compared without the search for what does not travel having seen it. The
//! deletion follows the checks at once, so that this time is short. Of what lies
//! beside a conversation a file that is no transcript is known by its name
//! alone: one that was rewritten under the same name is not noticed.

use std::path::{Path, PathBuf};

use serde_json::{json, Value};
use sha2::{Digest, Sha256};

use super::sessions::last_row;
use super::{
    find_transcript, harness_files, io_err, looks_like_session_id, nul_list, own_files,
    parse_worktrees, remove_any, same_path, text, transferable, Places, Worktree,
};
use crate::jobs::Job;
use crate::pack;
use crate::proc::{git_in, git_text};

/// Whether the source of a move may be deleted later on, before anything is
/// packed: its `fingerprint`, which comes back as `expect`.
pub(super) fn before_move(places: &Places, params: &Value) -> crate::Result<Value> {
    let leaving = Leaving::that_travels(places, params, |stays| {
        format!("a move would delete what does not travel: {stays}. Commit it to a branch, push it or put it elsewhere first, or copy instead")
    })?;
    Ok(json!({
        "repo": leaving.fingerprint()?,
        "sessions": marks(&conversations(places, params)),
    }))
}

/// A source that may be deleted now. Only [`Cleared::check`] makes one.
pub(super) struct Cleared {
    /// `None`: the repository is gone already, the conversations may be left.
    leaving: Option<Leaving>,
    /// As they were looked at: what turns up later is not deleted.
    conversations: Vec<Conversation>,
}

impl Cleared {
    /// `expect` is the export's fingerprint; a Deck that does not know it sends
    /// none, and then only what never travels is looked for.
    pub(super) fn check(places: &Places, params: &Value) -> crate::Result<Self> {
        let leaving = if Path::new(text(params, "repo")?).exists() {
            Some(Leaving::that_travels(places, params, |stays| {
                format!("nothing was removed, this did not travel: {stays}")
            })?)
        } else {
            None
        };
        let expect = params.get("expect").filter(|e| !e.is_null());
        let mut news = match (expect, &leaving) {
            (Some(then), Some(now)) => changed(&then["repo"], &now.fingerprint()?),
            _ => Vec::new(),
        };
        let conversations = conversations(places, params);
        if let Some(then) = expect {
            let now = marks(&conversations);
            let grown = differing(&then["sessions"], &now);
            news.extend(grown.iter().map(|id| format!("the session {id}")));
        }
        if !news.is_empty() {
            return Err(format!(
                "nothing was removed, this changed after it was packed: {}",
                some_of(&news)
            ));
        }
        Ok(Cleared {
            leaving,
            conversations,
        })
    }

    pub(super) fn remove(self, job: &Job) -> crate::Result<()> {
        if let Some(l) = &self.leaving {
            remove_worktrees(job, l)?;
        }
        // The conversations go last: they are what a stopped removal would need.
        for (file, side) in self.conversations.iter().filter_map(|c| c.at.as_ref()) {
            remove_any(file)?;
            remove_any(side)?;
        }
        Ok(())
    }
}

/// The part of a repository that a move deletes on the source: all of it, or
/// the chosen linked worktrees with their branches (the main checkout is the
/// repository itself and stays).
struct Leaving {
    main: String,
    whole: bool,
    all: Vec<Worktree>,
    gone: Vec<Worktree>,
}

impl Leaving {
    /// What is to go, when it may be deleted here and all of it travels. `lost`
    /// words the refusal around the names of what would not.
    fn that_travels(
        places: &Places,
        params: &Value,
        lost: impl Fn(String) -> String,
    ) -> crate::Result<Self> {
        let leaving = Leaving::of(Path::new(text(params, "repo")?), params)?;
        leaving.may_go(places)?;
        let stays = leaving.left_out()?;
        if stays.is_empty() {
            Ok(leaving)
        } else {
            Err(lost(some_of(&stays)))
        }
    }

    fn of(repo: &Path, params: &Value) -> crate::Result<Self> {
        let top = git_text(repo, &["rev-parse", "--show-toplevel"])
            .map_err(|e| format!("{} is not a git repository: {e}", repo.display()))?;
        let all = parse_worktrees(&git_text(repo, &["worktree", "list", "--porcelain"])?);
        let main = all.first().map(|w| w.path.clone()).unwrap_or(top);
        let whole = params.get("whole").and_then(Value::as_bool) == Some(true);
        let chosen: Vec<&str> = params
            .get("worktrees")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(|w| w.get("path")?.as_str())
            .collect();
        let gone = if whole {
            all.clone()
        } else {
            all.iter()
                .skip(1)
                .filter(|a| chosen.iter().any(|c| same_path(&a.path, c)))
                .cloned()
                .collect()
        };
        Ok(Leaving {
            main,
            whole,
            all,
            gone,
        })
    }

    fn main(&self) -> &Path {
        Path::new(&self.main)
    }

    fn may_go(&self, places: &Places) -> crate::Result<()> {
        if self.gone.is_empty() {
            return Ok(());
        }
        let main = &self.main;
        if let Some(home) = crate::home_dir() {
            if same_path(main, &home.to_string_lossy()) {
                return Err("refusing to remove the home folder".into());
            }
        }
        if let Some(inside) = &places.removable {
            let real = std::fs::canonicalize(main).unwrap_or_else(|_| PathBuf::from(main));
            let base = std::fs::canonicalize(inside).unwrap_or_else(|_| inside.clone());
            if !real.starts_with(&base) || real == base {
                return Err(format!(
                    "refusing to remove {main}: it is not inside {}",
                    inside.display()
                ));
            }
        }
        Ok(())
    }

    fn is_worktree(&self, at: &Path) -> bool {
        let at = at.to_string_lossy();
        self.all.iter().any(|a| same_path(&a.path, &at))
    }

    /// Whether the folder of a bare entry holds more than the repository and worktrees.
    fn loose_beside_bare(&self, dir: &Path) -> crate::Result<bool> {
        let git = self
            .main()
            .join(git_text(self.main(), &["rev-parse", "--git-common-dir"])?);
        let git = git
            .canonicalize()
            .map_err(|e| format!("{}: {e}", git.display()))?;
        self.loose(dir, &git)
    }

    /// A file outside `git` and the worktrees; empty folders are nothing.
    fn loose(&self, dir: &Path, git: &Path) -> crate::Result<bool> {
        let failed = |e: std::io::Error| format!("{}: {e}", dir.display());
        let is_git = dir.canonicalize().map_err(failed)? == git;
        let within = |w: &Worktree| {
            !same_path(&w.path, &dir.to_string_lossy()) && Path::new(&w.path).starts_with(dir)
        };
        if is_git && !self.all.iter().any(within) {
            return Ok(false);
        }
        for entry in std::fs::read_dir(dir).map_err(failed)? {
            let entry = entry.map_err(failed)?;
            let at = entry.path();
            if self.is_worktree(&at) || (is_git && gits_own(&entry.file_name().to_string_lossy())) {
                continue;
            }
            let folder = entry.file_type().map_err(failed)?.is_dir();
            if folder && at.canonicalize().is_ok_and(|a| a == git) {
                continue;
            }
            if !folder || self.loose(&at, git)? {
                return Ok(true);
            }
        }
        Ok(false)
    }

    /// What would be deleted although no pack carries it, in the user's words.
    /// Ignored files are not looked at: the dialog says that they go.
    fn left_out(&self) -> crate::Result<Vec<String>> {
        let mut out = Vec::new();
        if self.whole {
            if git_in(self.main(), &["rev-parse", "--verify", "-q", "refs/stash"]).is_ok() {
                out.push("stashed changes (git stash)".to_string());
            }
            // Also of branches that are checked out nowhere.
            let lfs = ["rev-parse", "--git-path", "lfs/objects"];
            let lfs = self.main().join(git_text(self.main(), &lfs)?);
            if std::fs::read_dir(lfs).is_ok_and(|mut d| d.next().is_some()) {
                out.push(format!("the Git LFS files of {}", self.main));
            }
            let unborn = self.all.first();
            let unborn = unborn.is_some_and(|w| w.head.is_none() && !w.bare);
            if unborn && !git_text(self.main(), &["for-each-ref", "--count=1"])?.is_empty() {
                out.push(format!(
                    "the history ({} is on a branch without a commit)",
                    self.main
                ));
            }
        }
        for inside in self.all.iter().filter(|a| !self.gone.contains(a)) {
            let at = Path::new(&inside.path);
            if self.gone.iter().any(|g| at.starts_with(&g.path)) {
                out.push(format!("the worktree {}", inside.path));
            }
        }
        let (_, skipped) =
            transferable(self.gone.clone(), &self.main, &std::env::temp_dir(), |p| {
                Path::new(p).is_dir()
            });
        for wt in &self.gone {
            let dir = Path::new(&wt.path);
            let skipped = skipped.contains(&wt.path);
            if let (true, Some(head)) = (skipped, &wt.head) {
                let kept = ["for-each-ref", "--count=1", "--contains", head];
                if git_text(self.main(), &kept)?.is_empty() {
                    out.push(format!("commits on no branch in {}", wt.path));
                }
            }
            if !dir.is_dir() {
                continue;
            }
            if wt.bare {
                // Of `proj/.git` git names `proj`, and nothing in it is known to git.
                if self.loose_beside_bare(dir)? {
                    out.push(format!(
                        "the files beside the bare repository in {}",
                        wt.path
                    ));
                }
                continue;
            }
            let mut files = own_files(dir, wt.head.is_some())?;
            if !skipped {
                files.extend(harness_files(dir));
            }
            // A worktree inside another one is looked at by itself.
            files.retain(|f| !self.is_worktree(&dir.join(f)));
            let staged = only_staged(dir)?;
            // (Before a first commit the files are packed from disk.)
            let unseen = match wt.head {
                Some(_) => unseen_edits(dir)?,
                None => Vec::new(),
            };
            if skipped {
                let nothing = files.is_empty() && staged.is_empty() && unseen.is_empty();
                if !nothing || !uncommitted(wt)?.is_empty() {
                    out.push(format!("uncommitted changes in {}", wt.path));
                }
            } else {
                for at in files.iter().map(|f| dir.join(f)).filter(|p| !p.is_file()) {
                    let what = match at {
                        ref p if p.is_symlink() => "link",
                        ref p if p.is_dir() => "repository",
                        _ => "file",
                    };
                    out.push(format!("the {what} {}", at.display()));
                }
                let at = |f: &String| dir.join(f).display().to_string();
                out.extend(staged.iter().map(|f| {
                    format!(
                        "the staged version of {}, which differs from the file",
                        at(f)
                    )
                }));
                out.extend(unseen.iter().map(|f| {
                    format!(
                        "the edit of {} that git does not see (skip-worktree or assume-unchanged)",
                        at(f)
                    )
                }));
                // Of these a pack has the pointers alone.
                let lfs = ["ls-files", "-z", "--", ":(attr:filter=lfs)"];
                if let Some(first) = nul_list(&git_in(dir, &lfs)?.stdout).first() {
                    out.push(format!("the Git LFS files of {} ({first})", wt.path));
                }
            }
            if wt.head.is_some() {
                out.extend(own_submodules(dir)?);
            }
        }
        out.dedup();
        Ok(out)
    }

    /// What is there now, to be compared before the deletion: the refs, and of
    /// each worktree its commit, its changes and its untracked files.
    fn fingerprint(&self) -> crate::Result<Value> {
        let all_refs = git_text(
            self.main(),
            &["for-each-ref", "--format=%(refname) %(objectname)"],
        )?;
        let refs: serde_json::Map<String, Value> = all_refs
            .lines()
            .filter_map(|l| l.split_once(' '))
            .filter(|(name, _)| {
                if self.whole {
                    // A fetch in between brings nothing that only this machine has.
                    return !name.starts_with("refs/remotes/");
                }
                let branch = name.strip_prefix("refs/heads/");
                branch.is_some() && self.gone.iter().any(|w| w.branch.as_deref() == branch)
            })
            .map(|(name, id)| (name.to_string(), json!(id)))
            .collect();
        let mut worktrees = serde_json::Map::new();
        for wt in &self.gone {
            let dir = Path::new(&wt.path);
            let mut files = serde_json::Map::new();
            let mut changes = String::new();
            if !wt.bare && dir.is_dir() {
                changes = crate::hex(&Sha256::digest(uncommitted(wt)?));
                let mut names = own_files(dir, wt.head.is_some())?;
                names.extend(harness_files(dir));
                for f in names {
                    if let Ok(m) = std::fs::metadata(dir.join(&f)) {
                        let at = m.modified().ok();
                        let at = at.and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok());
                        let at = at.map(|d| d.as_nanos()).unwrap_or(0);
                        if m.is_file() {
                            files.insert(f, json!(format!("{} {at}", m.len())));
                        }
                    }
                }
            }
            worktrees.insert(
                wt.path.clone(),
                json!({ "branch": wt.branch, "head": wt.head, "changes": changes, "files": files }),
            );
        }
        Ok(json!({ "refs": refs, "worktrees": worktrees }))
    }
}

/// What git itself keeps at the top of its folder.
fn gits_own(name: &str) -> bool {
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

/// `git diff --binary HEAD` of a worktree.
fn uncommitted(wt: &Worktree) -> crate::Result<Vec<u8>> {
    if wt.head.is_none() {
        return Ok(Vec::new());
    }
    Ok(git_in(Path::new(&wt.path), &["diff", "--binary", "HEAD"])?.stdout)
}

/// Files whose staged content is neither in the last commit nor on disk.
/// (Of an unfinished merge the sides are in their commits.)
fn only_staged(dir: &Path) -> crate::Result<Vec<String>> {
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
fn unseen_edits(dir: &Path) -> crate::Result<Vec<String>> {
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
fn own_submodules(dir: &Path) -> crate::Result<Vec<String>> {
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

/// The first few of `names`, and how many more.
fn some_of(names: &[String]) -> String {
    const SHOWN: usize = 6;
    let mut out = names[..names.len().min(SHOWN)].join(", ");
    if names.len() > SHOWN {
        out.push_str(&format!(" and {} more", names.len() - SHOWN));
    }
    out
}

/// The keys whose values differ between two objects.
fn differing<'a>(a: &'a Value, b: &'a Value) -> Vec<&'a String> {
    let keys = |v: &'a Value| v.as_object().into_iter().flat_map(|o| o.keys());
    let mut out: Vec<&String> = keys(a)
        .chain(keys(b))
        .filter(|k| a.get(k.as_str()) != b.get(k.as_str()))
        .collect();
    out.sort();
    out.dedup();
    out
}

/// What changed between two [`Leaving::fingerprint`]s, by name.
fn changed(then: &Value, now: &Value) -> Vec<String> {
    let mut out: Vec<String> = differing(&then["refs"], &now["refs"])
        .into_iter()
        .map(|name| name.trim_start_matches("refs/heads/").to_string())
        .collect();
    for path in differing(&then["worktrees"], &now["worktrees"]) {
        let (a, b) = (&then["worktrees"][path], &now["worktrees"][path]);
        if a.is_null() || b.is_null() {
            out.push(path.clone());
            continue;
        }
        if a["branch"] != b["branch"] || a["head"] != b["head"] {
            out.push(format!("the commit of {path}"));
        }
        if a["changes"] != b["changes"] {
            out.push(format!("the uncommitted changes in {path}"));
        }
        let files = differing(&a["files"], &b["files"]);
        out.extend(files.iter().map(|f| format!("{path}/{f}")));
    }
    out
}

/// A chosen session: its transcript and the folder beside it, when it is here.
struct Conversation {
    id: String,
    at: Option<(PathBuf, PathBuf)>,
}

fn conversations(places: &Places, params: &Value) -> Vec<Conversation> {
    let projects = places.claude_home.join("projects");
    params
        .get("sessions")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|s| s.as_str().or_else(|| s.get("session_id")?.as_str()))
        .filter(|id| looks_like_session_id(id))
        .map(|id| Conversation {
            id: id.to_string(),
            at: find_transcript(&projects, id).map(|(file, dir)| (file, dir.join(id))),
        })
        .collect()
}

/// Where each one ends: its file and the `uuid` of its last row, also of its
/// subagents'. (Rows without one are Claude's own notes, written when it closes
/// too.)
fn marks(conversations: &[Conversation]) -> Value {
    let marks = conversations.iter().map(|c| {
        let mark = c.at.as_ref().map(|(file, side)| {
            let mut ends = vec![json!([file.to_string_lossy(), last_uuid(file)])];
            for (rel, path) in pack::files_under(side).unwrap_or_default() {
                let end = rel.ends_with(".jsonl").then(|| last_uuid(&path));
                ends.push(json!([rel, end]));
            }
            crate::hex(&Sha256::digest(json!(ends).to_string()))
        });
        (c.id.clone(), json!(mark))
    });
    Value::Object(marks.collect())
}

fn last_uuid(transcript: &Path) -> Option<String> {
    last_row(transcript, Path::new("")).0
}

fn remove_worktrees(job: &Job, leaving: &Leaving) -> crate::Result<()> {
    let main = leaving.main();
    if leaving.whole {
        job.set_phase("Removing the repository", Some(30));
        for wt in leaving.gone.iter().skip(1) {
            let _ = git_in(main, &["worktree", "remove", "--force", &wt.path]);
            remove_any(Path::new(&wt.path))?;
        }
        return remove_any(main);
    }
    for wt in &leaving.gone {
        job.set_phase(
            &format!("Removing {}", wt.branch.as_deref().unwrap_or(&wt.path)),
            Some(50),
        );
        git_in(main, &["worktree", "remove", "--force", &wt.path])?;
        if let Some(b) = &wt.branch {
            let _ = git_in(main, &["branch", "-D", b]);
        }
    }
    Ok(())
}
