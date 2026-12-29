//! What the next attempt is told: goal, limits, decisions, facts, failed
//! tries, open findings, effects, `next`, paths; never the transcript.

use std::path::Path;

use deck_constructs::ledger::{known, short, Ledger, Query};
use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::effects::{again, Again};
use crate::review::{Proof, Verdict};
use crate::task::Task;

/// The whole of it, as the bots' (`deck_constructs::ledger`).
pub const MAX: usize = 12 * 1024;

/// The state of the worktree when the last attempt ended, so that the next
/// one sees a difference.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Worktree {
    pub path: String,
    pub head: Option<String>,
    /// `git status --porcelain`, cut.
    pub status: String,
    pub files: Vec<Artifact>,
}

/// A file inside the workspace, never outside it, also not by a link.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Artifact {
    /// Relative, with `/`.
    pub path: String,
    pub sha256: String,
}

/// So many changed files are looked into, and none larger than this.
const FILES: usize = 200;
const FILE_MAX: u64 = 8 * 1024 * 1024;

pub(crate) fn command(path: &Path, args: &[&str]) -> std::process::Command {
    let mut c = std::process::Command::new("git");
    c.arg("-C").arg(path).args(args);
    // It only looks: the index is another one's to lock.
    c.env("GIT_OPTIONAL_LOCKS", "0")
        .env("GIT_TERMINAL_PROMPT", "0")
        .stdin(std::process::Stdio::null());
    #[cfg(windows)]
    std::os::windows::process::CommandExt::creation_flags(&mut c, 0x0800_0000);
    c
}

pub(crate) fn git(path: &Path, args: &[&str]) -> Option<Vec<u8>> {
    let out = command(path, args).output().ok()?;
    out.status.success().then_some(out.stdout)
}

/// The hash of a file of the workspace, or why it is none.
pub fn artifact(root: &Path, path: &str) -> Result<Artifact, String> {
    let outside = || format!("{path} is not a file inside the workspace");
    let real = |p: &Path| std::fs::canonicalize(p).map_err(|_| outside());
    let (root, file) = (real(root)?, real(&root.join(path))?);
    let inside = file.strip_prefix(&root).map_err(|_| outside())?;
    let size = std::fs::metadata(&file).ok().filter(|m| m.is_file());
    if size.ok_or_else(outside)?.len() > FILE_MAX {
        return Err(format!("{path} is too large"));
    }
    let bytes = std::fs::read(&file).map_err(|e| format!("{path}: {e}"))?;
    Ok(Artifact {
        path: inside.to_string_lossy().replace('\\', "/"),
        sha256: deck_constructs::digest(&bytes),
    })
}

/// The worktree as it is now.
pub fn look(path: &Path) -> Worktree {
    let text = |b: Vec<u8>| String::from_utf8_lossy(&b).trim().to_string();
    let args = ["status", "--porcelain", "-z", "--untracked-files=all"];
    let status = git(path, &args).unwrap_or_default();
    let status = String::from_utf8_lossy(&status).into_owned();
    let (mut lines, mut files) = (Vec::new(), Vec::new());
    let mut parts = status.split('\0').filter(|p| !p.is_empty());
    // Its paths are of the repository's top, not of this folder.
    let top = git(path, &["rev-parse", "--show-toplevel"]).map(text);
    let top = top.map_or(path.to_path_buf(), Into::into);
    while let Some(entry) = parts.next() {
        lines.push(entry);
        if entry.starts_with('R') || entry.starts_with('C') {
            // The old name.
            parts.next();
        }
        if files.len() < FILES {
            files.extend(entry.get(3..).and_then(|p| artifact(&top, p).ok()));
        }
    }
    Worktree {
        path: path.to_string_lossy().into_owned(),
        head: git(path, &["rev-parse", "HEAD"]).map(text),
        status: cut(&lines.join("\n"), 2000),
        files,
    }
}

/// What the ledger kept of the folder when the last attempt ended.
pub fn left(ledger: &Ledger, task: &str) -> Option<Worktree> {
    let q = Query {
        no_bot: true,
        task: Some(task.into()),
        kind: Some("run".into()),
        limit: 20,
        ..Default::default()
    };
    let (found, _) = ledger.search(&q).ok()?;
    let mut trees = found.into_iter().filter(|r| r.data["what"] == "cut");
    serde_json::from_value(trees.next()?.data["worktree"].take()).ok()
}

pub(crate) fn cut(text: &str, max: usize) -> String {
    if text.len() <= max {
        return text.into();
    }
    let end = (0..=max).rev().find(|n| text.is_char_boundary(*n));
    format!("{}…", &text[..end.unwrap_or(0)])
}

/// A title and as many of its lines as fit.
fn part(out: &mut Vec<String>, title: &str, lines: Vec<String>, max: usize) {
    if lines.is_empty() {
        return;
    }
    let (all, mut used, mut shown) = (lines.len(), 0, Vec::new());
    for l in lines {
        used += l.len() + 1;
        if used > max && !shown.is_empty() {
            break;
        }
        shown.push(l);
    }
    let more = all - shown.len();
    out.push(format!("\n{title}:\n{}", shown.join("\n")));
    if more > 0 {
        out.push(format!("({more} more: task show)"));
    }
}

/// What a brief is made of, beside the ledger.
#[derive(Default)]
pub struct Of<'a> {
    /// The tasks above, the nearest first.
    pub above: &'a [Task],
    pub children: &'a [Task],
    /// What waits for the user, a line each.
    pub holds: Vec<String>,
    /// The folder now.
    pub now: Option<Worktree>,
    /// What it reviews (`review::told`).
    pub review: Option<String>,
}

/// What the next session of a task is given: never what the one before said
/// or was told, only what stands on disk.
pub fn brief(ledger: Option<&Ledger>, t: &Task, of: Of) -> String {
    let mut say = vec![
        "You work on the task below, which may have been begun by another session. Go on from where it stands: look at \
the files as they are, do not begin anew, and do nothing outside this folder a second time."
            .to_string(),
        format!("Task: {} ({})", short(&t.title, 200), t.id),
        format!("Goal: {}", cut(&t.goal, 1500)),
    ];
    let accept = t.accept.iter().map(|a| format!("- {}", short(a, 300)));
    part(&mut say, "Done when", accept.collect(), 1500);
    let l = &t.limits;
    let limits = [
        l.minutes.map(|n| format!("{n} minutes")),
        l.attempts.map(|n| format!("{n} attempts")),
        l.workers.map(|n| format!("{n} workers at a time")),
        l.tokens.map(|n| format!("{n} tokens")),
    ];
    let limits: Vec<String> = limits.into_iter().flatten().collect();
    if !limits.is_empty() {
        say.push(format!("Limits: {}", limits.join(", ")));
    }
    say.extend(of.review);
    if let Some(next) = &t.next {
        say.push(format!("Next step: {}", cut(next, 800)));
    }

    let mut head = vec![format!("Folder: {}", t.worktree.as_ref().unwrap_or(&t.cwd))];
    let above = of.above.iter();
    let above = above.map(|t| format!("- {}: {}", short(&t.title, 100), short(&t.goal, 400)));
    part(&mut head, "It is a part of", above.take(3).collect(), 600);
    if let Some(w) = &t.wait {
        head.push(format!("It was stopped: {}", short(&w.what, 400)));
    }
    let effects = t.effects.iter().rev().map(|e| {
        let what = match again(e) {
            Again::Yes => "",
            Again::Exists => " It is there: do not do it again.",
            Again::AfterProof => " Nobody knows whether it was done: look at the target, then say so with `task effect`.",
        };
        let target = json!(e.target).to_string();
        let state = json!(e.state);
        format!("- {} {} {}: {}.{what}", e.id, e.kind.word(), short(&target, 200), state.as_str().unwrap_or(""))
    });
    part(
        &mut head,
        "Done outside the folder",
        effects.collect(),
        1500,
    );
    let last = t.reviews.last().filter(|r| r.verdict == Verdict::Changes);
    let findings = last.iter().flat_map(|r| &r.findings).map(|f| {
        let at = match &f.proof {
            Proof::Place { file, line } => format!("{file}:{line}"),
            Proof::Command { command, output } => {
                format!("`{}` gives {}", short(command, 100), short(output, 200))
            }
            Proof::Artifact(a) => a.path.clone(),
        };
        let must = if f.blocks { "" } else { " (not needed)" };
        format!("- {}{must}: {at}", short(&f.text, 300))
    });
    part(
        &mut head,
        "Findings of the last review, still open",
        findings.collect(),
        1500,
    );
    let steps = of.children.iter().map(|c| {
        let said = c
            .result
            .as_deref()
            .or(c.wait.as_ref().map(|w| w.what.as_str()));
        format!(
            "- {} is {}: {}",
            c.id,
            c.at.word(),
            short(said.unwrap_or(&c.title), 300)
        )
    });
    part(&mut head, "Its steps", steps.collect(), 1200);
    let changes = t.switches.iter().rev().take(3);
    let changes = changes.map(|s| {
        format!(
            "- {} to {}: {}",
            s.from.provider,
            s.to.provider,
            short(&s.why, 200)
        )
    });
    part(&mut head, "It changed hands", changes.collect(), 500);
    if let Some(now) = &of.now {
        if !now.status.is_empty() {
            let status = now.status.lines().map(Into::into).collect();
            part(&mut head, "Not committed (git status)", status, 1000);
        }
        let before = ledger.and_then(|l| left(l, &t.id));
        if let Some(before) = before {
            let since = differs(&before, now);
            part(
                &mut head,
                "Changed since the last attempt ended, by somebody else",
                since,
                600,
            );
        }
    }
    let more = format!("deck-server task show {}", t.id);
    let known = match ledger {
        Some(l) => known(l, None, Some(&t.id), &head, of.holds, &more),
        None => head.join("\n"),
    };
    format!("{}\n\n{known}", say.join("\n"))
}

fn differs(before: &Worktree, now: &Worktree) -> Vec<String> {
    let mut out = Vec::new();
    if before.head != now.head {
        let name = |h: &Option<String>| h.clone().unwrap_or("nothing".into());
        out.push(format!(
            "- HEAD was {}, is {}",
            name(&before.head),
            name(&now.head)
        ));
    }
    let of = |w: &Worktree, path: &str| w.files.iter().find(|f| f.path == path).cloned();
    for f in &now.files {
        if of(before, &f.path).as_ref() != Some(f) {
            out.push(format!("- {}", f.path));
        }
    }
    for f in &before.files {
        if of(now, &f.path).is_none() {
            out.push(format!("- {} (committed, or put back)", f.path));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::desk::{By, Desk, Start};
    use crate::fake::MemoryTasks;
    use crate::review::{Finding, Review};
    use crate::task::{Attempt, Note, Open, Tasks};
    use crate::tree::Left;

    struct Dir(std::path::PathBuf);
    impl Drop for Dir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
    fn dir() -> Dir {
        let d =
            std::env::temp_dir().join(format!("deck-brief-{}", deck_constructs::runs::random()));
        std::fs::create_dir_all(&d).unwrap();
        Dir(d)
    }

    #[test]
    fn a_link_out_of_the_workspace_is_no_artifact() {
        let d = dir();
        let root = d.0.join("w");
        std::fs::create_dir_all(root.join("sub")).unwrap();
        std::fs::write(d.0.join("secret"), "s").unwrap();
        std::fs::write(root.join("sub/a.txt"), "a").unwrap();
        assert_eq!(
            artifact(&root, "sub/../sub/a.txt").unwrap().path,
            "sub/a.txt"
        );
        for bad in ["../secret", "sub", "none"] {
            assert!(artifact(&root, bad).is_err(), "{bad}");
        }
        assert!(artifact(&root, &d.0.join("secret").to_string_lossy()).is_err());
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(d.0.join("secret"), root.join("link")).unwrap();
            assert!(artifact(&root, "link").is_err());
        }
    }

    #[test]
    fn the_next_attempt_gets_what_is_open_and_never_the_dialogue() {
        let d = dir();
        let w = d.0.join("w");
        std::fs::create_dir_all(&w).unwrap();
        assert!(git(&w, &["init", "-q"]).is_some());
        std::fs::write(w.join("half.txt"), "half").unwrap();
        let (tasks, ledger) = (MemoryTasks::default(), Ledger::open(d.0.join("ledger")));
        let secret = "correct horse battery";
        let desk = Desk {
            tasks: &tasks,
            ledger: Some(&ledger),
            secrets: vec![("vault:DOOR".into(), secret.into())],
            now: 1_800_000_000_000,
        };
        let here = Attempt {
            pane: "w1:p1".into(),
            provider: "claude".into(),
            ..Default::default()
        };
        let by = By {
            pane: Some("w1:p1".into()),
            mark: None,
        };
        let open = Open {
            title: "Login".into(),
            goal: format!("A user signs in, not with {secret}"),
            accept: vec!["the tests pass".into()],
            cwd: Some(w.to_string_lossy().into_owned()),
            here: true,
            ..Default::default()
        };
        let mut t = desk.open(&open, &by, Some(here), None, None).unwrap();
        for (kind, text) in [
            ("fact", format!("the door opens with {secret}")),
            ("next", "Write the tests".into()),
        ] {
            let n = Note {
                id: t.id.clone(),
                kind: kind.into(),
                text,
            };
            t = desk.note(&n, &json!(n), &by).unwrap();
        }
        t.reviews.push(Review {
            id: "R1".into(),
            by: "x/a1".into(),
            session: "s".into(),
            at_ms: 1,
            verdict: Verdict::Changes,
            tree: "abc".into(),
            findings: vec![Finding {
                text: "An empty password is accepted".into(),
                blocks: true,
                proof: Proof::Place {
                    file: "src/login.ts".into(),
                    line: 41,
                },
            }],
        });
        t = desk.put(&t).unwrap();
        t = desk
            .cut(&t.id, 1, "it was killed", Some(&look(&w)))
            .unwrap();
        let start = Start::default();
        t = desk.begin(&t.id, t.rev, &start, &Left::Gone).unwrap();
        // Somebody else was here meanwhile.
        std::fs::write(w.join("other.txt"), "new").unwrap();
        let of = Of {
            now: Some(look(&w)),
            ..Default::default()
        };
        let text = brief(Some(&ledger), &t, of);
        for there in [
            "Goal: A user signs in",
            "- the tests pass",
            "Next step: Write the tests",
            "An empty password is accepted: src/login.ts:41",
            "the door opens with [vault:DOOR]",
            "?? half.txt",
            "by somebody else:\n- other.txt",
        ] {
            assert!(text.contains(there), "{there} in {text}");
        }
        assert!(!text.contains(secret) && text.len() < MAX + 2000, "{text}");
        let on_disk = std::fs::read_to_string(d.0.join("ledger/000001.jsonl")).unwrap();
        assert!(
            !on_disk.contains(secret) && !json!(tasks.all().unwrap()).to_string().contains(secret)
        );
    }
}
