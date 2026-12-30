//! A verdict of another session than the author's, for one state of the tree.
//! The reviewer is neither above nor below the author; MAIN that wrote the
//! change itself may not review it. It gets goal, acceptance, diff and
//! artefacts, not the author's dialogue.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use deck_constructs::ledger::short;
use deck_constructs::turn::At;
use serde::{Deserialize, Serialize};

use crate::brief::{artifact, command, git, Artifact};
use crate::desk::{By, Desk, Refused};
use crate::plan::Step;
use crate::task::{On, StoreError, Task, Wait};

/// The same error or findings so often: held, with the reason.
pub const ROUNDS: u32 = 3;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Review {
    /// `R<n>` in the task that is reviewed.
    pub id: String,
    /// `<task>/a<n>` of the reviewer, and its session.
    pub by: String,
    pub session: String,
    pub at_ms: u64,
    pub verdict: Verdict,
    /// Of the whole worktree, uncommitted files included. Made with an index
    /// and an object folder of its own: nothing untracked gets into the repository.
    pub tree: String,
    pub findings: Vec<Finding>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Verdict {
    Passed,
    /// The findings go back to the author.
    Changes,
    /// The reviewer could not judge it.
    Unable,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Finding {
    pub text: String,
    /// Must be mended before the step is done.
    pub blocks: bool,
    /// Without one it is refused.
    pub proof: Proof,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Proof {
    Place { file: String, line: u32 },
    Command { command: String, output: String },
    Artifact(Artifact),
}

/// What a review is worth now.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Worth {
    Valid,
    /// The tree is another one by now.
    Stale,
}

impl Review {
    pub fn worth(&self, tree: &str) -> Worth {
        if self.tree == tree {
            Worth::Valid
        } else {
            Worth::Stale
        }
    }
    /// Is it the yes a required review asks for?
    pub fn passes(&self, tree: &str) -> bool {
        let blocks = self.findings.iter().any(|f| f.blocks);
        self.verdict == Verdict::Passed && !blocks && self.worth(tree) == Worth::Valid
    }
}

/// So many findings one review may have.
const FINDINGS: usize = 50;

/// The parameters of `deck.task.review`; `id` is the task that is reviewed.
#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct Said {
    pub id: String,
    pub verdict: Verdict,
    /// The state that was looked at, as the reviewer's brief names it.
    pub tree: String,
    #[serde(default)]
    pub findings: Vec<Finding>,
}

/// A folder that is gone with its value.
struct Own(PathBuf);

impl Own {
    fn new() -> std::io::Result<Own> {
        let name = format!("deck-tree-{}", deck_constructs::runs::random());
        let path = std::env::temp_dir().join(name);
        #[cfg_attr(not(unix), allow(unused_mut))]
        let mut dir = std::fs::DirBuilder::new();
        // What lies uncommitted in a worktree is nobody else's to read.
        #[cfg(unix)]
        std::os::unix::fs::DirBuilderExt::mode(&mut dir, 0o700);
        dir.create(&path)?;
        Ok(Own(path))
    }
}

impl Drop for Own {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// The name of all that is in the worktree of `folder` now, but for what git
/// ignores and what a submodule has uncommitted. The index is a copy, and new
/// objects go to a folder that is deleted at once: the repository gets
/// neither an object nor a ref, so nothing untracked stays in it.
pub fn tree(folder: &Path) -> Result<String, String> {
    let none = || format!("{} is not in a git repository", folder.display());
    let line = |b: Vec<u8>| String::from_utf8_lossy(&b).trim().to_string();
    let ask = |args: &[&str]| git(folder, args).map(line).ok_or_else(none);
    let path = |what| ask(&["rev-parse", "--path-format=absolute", "--git-path", what]);
    let top = ask(&["rev-parse", "--show-toplevel"])?;
    let (objects, index) = (path("objects")?, path("index")?);
    let own = Own::new().map_err(|e| e.to_string())?;
    let (own_objects, own_index) = (own.0.join("objects"), own.0.join("index"));
    std::fs::create_dir(&own_objects).map_err(|e| e.to_string())?;
    // With it only what changed is read again. A new repository has none.
    if std::fs::copy(&index, &own_index).is_ok() {
        let _ = keep_age(Path::new(&index), &own_index);
    }
    let run = |args: &[&str]| {
        let mut c = command(Path::new(&top), &[]);
        // A filter of git-lfs would put a copy into the repository.
        for off in [
            "core.fsmonitor=false",
            "filter.lfs.process=",
            "filter.lfs.clean=",
            "filter.lfs.required=false",
        ] {
            c.args(["-c", off]);
        }
        c.args(args)
            .env("GIT_INDEX_FILE", &own_index)
            .env("GIT_OBJECT_DIRECTORY", &own_objects)
            .env("GIT_ALTERNATE_OBJECT_DIRECTORIES", &objects);
        let out = c.output().map_err(|e| e.to_string())?;
        if !out.status.success() {
            return Err(line(out.stderr));
        }
        Ok(line(out.stdout))
    };
    run(&["add", "--all", "."])?;
    run(&["write-tree"])
}

/// Git reads a file again that is as new as its index even when size and time
/// are the same. A copy that looks younger would let such an edit pass unseen.
fn keep_age(index: &Path, copy: &Path) -> std::io::Result<()> {
    let at = std::fs::metadata(index)?.modified()?;
    let whole = at
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    std::fs::File::options()
        .write(true)
        .open(copy)?
        .set_modified(std::time::UNIX_EPOCH + std::time::Duration::from_secs(whole))
}

/// The finding with its proof looked at, as far as that can be done here.
fn proven(root: &Path, f: &Finding) -> Result<Finding, String> {
    let mut f = f.clone();
    if f.text.trim().is_empty() {
        return Err("a finding says what is wrong".into());
    }
    match &mut f.proof {
        Proof::Place { file, line } => {
            let real = artifact(root, file)?;
            let bytes = std::fs::read(root.join(&real.path)).map_err(|e| e.to_string())?;
            let lines = String::from_utf8_lossy(&bytes).lines().count().max(1);
            if *line == 0 || *line as usize > lines {
                return Err(format!("{file} has {lines} lines, not {line}"));
            }
            *file = real.path;
        }
        Proof::Command { command, output } => {
            if command.trim().is_empty() || output.trim().is_empty() {
                return Err("a command is a proof with its output".into());
            }
        }
        Proof::Artifact(a) => {
            let real = artifact(root, &a.path)?;
            if real.sha256 != a.sha256 {
                return Err(format!("{} is another file by now", a.path));
            }
            *a = real;
        }
    }
    Ok(f)
}

/// What a finding is about, whatever its words and its line are this time.
fn about(f: &Finding) -> String {
    match &f.proof {
        Proof::Place { file, .. } => file.clone(),
        Proof::Command { command, .. } => format!("`{command}`"),
        Proof::Artifact(a) => a.path.clone(),
    }
}

/// What was found in each of the last [`ROUNDS`] reviews.
fn again_and_again(reviews: &[Review]) -> Option<String> {
    let last = reviews.len().checked_sub(ROUNDS as usize)?;
    let of = |r: &Review| -> BTreeSet<String> {
        let blocks = r.findings.iter().filter(|f| f.blocks);
        blocks.map(about).collect()
    };
    let mut rounds = reviews[last..].iter().map(of);
    let first = rounds.next()?;
    let same = rounds.fold(first, |a, b| &a & &b);
    same.into_iter().next()
}

pub(crate) fn on_review(what: String) -> Wait {
    Wait {
        on: On::Review,
        what,
        until_ms: None,
        looks: 0,
    }
}

/// The step that must say yes before this one is done.
pub(crate) fn required<'a>(up: &'a Task, task: &Task) -> Option<&'a Step> {
    let own = task.id.rsplit_once('/')?.1;
    let of = |s: &&Step| s.review.as_ref().is_some_and(|r| r.required && r.of == own);
    up.plan.as_ref()?.steps.iter().find(of)
}

impl Desk<'_> {
    /// The task above, and the step of its plan that this one is.
    pub(crate) fn in_plan(&self, task: &Task) -> Result<Option<(Task, Step)>, Refused> {
        let Some((up, own)) = task.id.rsplit_once('/') else {
            return Ok(None);
        };
        let up = match self.tasks.get(up) {
            Ok(up) => up,
            Err(StoreError::Missing) => return Ok(None),
            Err(e) => return Err(crate::desk::refused(e)),
        };
        let step = up.plan.iter().flat_map(|p| &p.steps).find(|s| s.id == own);
        let step = step.cloned();
        Ok(step.map(|s| (up, s)))
    }

    /// The task this one reviews.
    pub fn reviewed(&self, task: &Task) -> Result<Option<Task>, Refused> {
        let Some((up, step)) = self.in_plan(task)? else {
            return Ok(None);
        };
        let of = step
            .review
            .map(|r| self.get(&format!("{}/{}", up.id, r.of)));
        of.transpose()
    }

    /// `up` is about to be done, and the state of its files is `now`: a
    /// step whose yes was for another state is looked at again, unless a later
    /// step changed them, as the plan wants it.
    pub(crate) fn passed_still(&self, up: &Task, now: &str) -> Result<(), Refused> {
        let steps = || up.plan.iter().flat_map(|p| &p.steps);
        let done = |step: &str| {
            let t = self.tasks.get(&format!("{}/{step}", up.id)).ok();
            t.filter(|t| t.at == At::Done)
        };
        let mut again = Vec::new();
        for s in steps() {
            let Some(r) = s.review.as_ref().filter(|r| r.required) else {
                continue;
            };
            let (Some(mut of), Some(mut own)) = (done(&r.of), done(&s.id)) else {
                continue;
            };
            let run = own.run();
            let yes = of
                .reviews
                .iter()
                .rev()
                .find(|r| Some(&r.by) == run.as_ref());
            let Some(at) = yes
                .filter(|y| y.verdict == Verdict::Passed && !y.passes(now))
                .map(|y| y.at_ms)
            else {
                continue;
            };
            let writes = |o: &&Step| o.writes && o.review.is_none() && o.id != r.of;
            let mut others = steps().filter(writes).filter_map(|o| done(&o.id));
            if others.any(|t| t.moved_ms > at) {
                continue;
            }
            // The reviewer first: cut off here, it looks once more for nothing.
            self.again(&mut own)?;
            self.put(&own)?;
            let what = format!("{} says whether it is done", s.id);
            self.moves(&mut of, At::Waiting, Some(on_review(what)));
            self.put(&of)?;
            again.push(r.of.clone());
        }
        if again.is_empty() {
            return Ok(());
        }
        let why = format!(
            "the files changed after they were reviewed, so these are looked at again: {}. Say it when they are over",
            again.join(", ")
        );
        Err(("not_ready", why))
    }

    /// The word of the step that reviews this task. `now`: [`tree`] of its folder.
    /// The answer is the task that was reviewed.
    pub fn review(&self, said: Said, by: &By, now: &str) -> Result<Task, Refused> {
        let no = || {
            let why = "only the step of the plan that reviews it says this: not who made the change, nor a session above \
or below it, nor one of before";
            Err(("not_yours", why.to_string()))
        };
        let mut task = self.get(&said.id)?;
        let Some(mut own) = self.of_caller(by)? else {
            return no();
        };
        let step = self.in_plan(&own)?;
        let is_of = |s: &Step| {
            let of = s.review.as_ref();
            of.is_some_and(|r| {
                task.id == format!("{}/{}", own.parent.as_deref().unwrap_or(""), r.of)
            })
        };
        let Some((up, step)) = step.filter(|(_, s)| is_of(s)) else {
            return no();
        };
        let (Some(me), made) = (own.attempt.clone(), task.attempt.as_ref()) else {
            return no();
        };
        if made.is_some_and(|a| a.pane == me.pane || a.session == me.session) {
            return no();
        }
        if matches!(task.at, At::Cancelled | At::Failed) {
            return Err(("not_open", format!("the task is {}", task.at.word())));
        }
        if said.tree != now {
            let why =
                format!("the files are not those you looked at: they are {now} now. Look again");
            return Err(("conflict", why));
        }
        let invalid = |why: String| Err(("invalid_params", why));
        if said.findings.len() > FINDINGS {
            return invalid(format!("at most {FINDINGS} findings, the worst first"));
        }
        let blocks = said.findings.iter().any(|f| f.blocks);
        match said.verdict {
            Verdict::Passed if blocks => {
                return invalid(
                    "it has findings that must be mended: the verdict is `changes`".into(),
                );
            }
            Verdict::Changes if !blocks => {
                return invalid("`changes` needs a finding with \"blocks\": true".into());
            }
            Verdict::Unable if said.findings.is_empty() => {
                return invalid("`unable` needs a finding that says what stood in the way".into());
            }
            _ => {}
        }
        let root = PathBuf::from(task.worktree.as_ref().unwrap_or(&task.cwd));
        let mut findings = Vec::new();
        for (n, f) in said.findings.iter().enumerate() {
            let mut f = match proven(&root, f) {
                Ok(f) => f,
                Err(why) => return invalid(format!("finding {}: {why}", n + 1)),
            };
            f.text = short(&self.clean(&f.text), 1000);
            if let Proof::Command { command, output } = &mut f.proof {
                *command = short(&self.clean(command), 300);
                *output = short(&self.clean(output), 1000);
            }
            findings.push(f);
        }
        task.reviews.push(Review {
            id: format!("R{}", task.reviews.len() + 1),
            by: crate::task::attempt_id(&own.id, me.n),
            session: me.session,
            at_ms: self.now,
            verdict: said.verdict,
            tree: said.tree,
            findings,
        });
        let asked = required(&up, &task).is_some_and(|s| s.id == step.id);
        if asked && task.wait.as_ref().is_some_and(|w| w.on == On::Review) {
            match said.verdict {
                Verdict::Passed => self.moves(&mut task, At::Done, None),
                Verdict::Changes => match again_and_again(&task.reviews) {
                    Some(what) => {
                        let what = format!("{ROUNDS} reviews in a row found something in {what}: another way is needed");
                        self.held(&mut task, On::Limit, what);
                    }
                    None => self.again(&mut task)?,
                },
                Verdict::Unable => {}
            }
        }
        // The change first: a reviewer that is cut off here looks once more.
        let task = self.put(&task)?;
        self.ends(&mut own);
        if said.verdict == Verdict::Unable {
            let what = task.reviews.last().map(|r| r.findings[0].text.clone());
            let wait = Wait {
                on: On::User,
                what: format!("it could not judge: {}", what.unwrap_or_default()),
                until_ms: None,
                looks: 0,
            };
            self.moves(&mut own, At::Failed, Some(wait));
        } else if asked && !task.at.over() {
            // There will be something to look at again.
            self.again(&mut own)?;
        } else {
            let last = task.reviews.last().expect("just put there");
            own.result = Some(words(last));
            self.moves(&mut own, At::Done, None);
        }
        self.put(&own)?;
        Ok(task)
    }
}

/// A review in a line.
pub(crate) fn words(r: &Review) -> String {
    let word = match r.verdict {
        Verdict::Passed => "passed",
        Verdict::Changes => "changes are needed",
        Verdict::Unable => "could not be judged",
    };
    let texts: Vec<&str> = r.findings.iter().map(|f| f.text.as_str()).collect();
    match texts.is_empty() {
        true => format!("{}: {word}", r.id),
        false => format!("{}: {word}. {}", r.id, texts.join("\n")),
    }
}

/// What a reviewer is given of the change: never what its author was told or said on the way.
pub fn told(of: &Task, tree: &Result<String, String>) -> String {
    let folder = Path::new(of.worktree.as_ref().unwrap_or(&of.cwd));
    let base = of.base.as_deref().unwrap_or("HEAD");
    let mut say = vec![
        format!(
            "You review the work of another session, {} ({}). Change no file.",
            short(&of.title, 200),
            of.id
        ),
        format!("Its goal: {}", short(&of.goal, 1500)),
    ];
    if !of.accept.is_empty() {
        say.push(format!("Done when: {}", short(&of.accept.join("; "), 1500)));
    }
    if let Some(result) = &of.result {
        say.push(format!(
            "Its author says it is done: {}",
            short(result, 800)
        ));
    }
    say.push(format!(
        "The change: `git diff {base}`, and the files git does not track."
    ));
    let stat = git(folder, &["diff", "--stat", base]);
    let stat = stat.map(|b| String::from_utf8_lossy(&b).trim_end().to_string());
    if let Some(stat) = stat.filter(|s| !s.is_empty()) {
        say.push(crate::brief::cut(&stat, 1500));
    }
    let id = &of.id;
    say.push(match tree {
        Ok(tree) => format!(
            "You look at the state {tree}; if a file changes, your verdict is refused. Say it once, and that ends your \
part:\ndeck-server task review {id} --tree {tree} --verdict passed|changes|unable [--findings FILE]\nThe file is a JSON \
list, the worst first: {{\"text\", \"blocks\": must it be mended, \"proof\"}}. A proof is one of \
{{\"kind\":\"place\",\"file\",\"line\"}}, {{\"kind\":\"command\",\"command\",\"output\"}}, \
{{\"kind\":\"artifact\",\"path\",\"sha256\"}}; without one a finding is refused."
        ),
        Err(why) => format!("Its state cannot be named, so no verdict can be given: {why}"),
    });
    say.join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fake::MemoryTasks;
    use crate::plan::{Plan, ReviewOf};
    use crate::task::{Attempt, Open, Tasks};

    fn review(n: u32, verdict: Verdict, findings: Vec<Finding>) -> Review {
        Review {
            id: format!("R{n}"),
            by: "t/check/a1".into(),
            session: "s".into(),
            at_ms: 1,
            verdict,
            tree: "abc".into(),
            findings,
        }
    }

    #[test]
    fn a_verdict_is_for_one_tree() {
        let r = review(1, Verdict::Passed, vec![]);
        assert!(r.passes("abc") && !r.passes("abd"));
        assert_eq!(r.worth("abd"), Worth::Stale);
    }

    fn run(dir: &Path, args: &[&str]) -> String {
        let mut c = command(
            dir,
            &[
                "-c",
                "user.name=t",
                "-c",
                "user.email=t@example.com",
                "-c",
                "commit.gpgsign=false",
            ],
        );
        let out = c.args(args).output().unwrap();
        assert!(out.status.success(), "{args:?} {out:?}");
        String::from_utf8_lossy(&out.stdout).trim().to_string()
    }

    /// A repository with one commit.
    fn repo() -> Own {
        let d = Own::new().unwrap();
        run(&d.0, &["init", "-q"]);
        std::fs::write(d.0.join("login.ts"), "one\ntwo\n").unwrap();
        std::fs::write(d.0.join(".gitignore"), "out\n").unwrap();
        run(&d.0, &["add", "."]);
        run(&d.0, &["commit", "-qm", "first"]);
        d
    }

    fn all_files(dir: &Path, out: &mut Vec<PathBuf>) {
        for e in std::fs::read_dir(dir).unwrap().flatten() {
            let path = e.path();
            if path.is_dir() {
                all_files(&path, out);
            } else {
                out.push(path);
            }
        }
    }

    #[test]
    fn the_name_of_a_state_leaves_nothing_in_the_repository() {
        let d = repo();
        let kept = || {
            let mut files = Vec::new();
            all_files(&d.0.join(".git"), &mut files);
            files.sort();
            let index = std::fs::read(d.0.join(".git/index")).unwrap();
            (files, index)
        };
        let first = tree(&d.0).unwrap();
        assert_eq!(first, run(&d.0, &["rev-parse", "HEAD^{tree}"]));
        let before = kept();
        std::fs::write(d.0.join("key.txt"), "a secret nobody committed").unwrap();
        let with = tree(&d.0).unwrap();
        assert_ne!(with, first);
        std::fs::write(d.0.join("login.ts"), "one\nTWO\n").unwrap();
        let changed = tree(&d.0).unwrap();
        assert_ne!(changed, with);
        // A folder of it is the same worktree; what git ignores is no change.
        std::fs::create_dir(d.0.join("out")).unwrap();
        std::fs::write(d.0.join("out/log"), "x").unwrap();
        assert_eq!(tree(&d.0.join("out")).unwrap(), changed);
        assert!(kept() == before, "something was written into .git");
        // Put back, it is the state of before.
        std::fs::write(d.0.join("login.ts"), "one\ntwo\n").unwrap();
        std::fs::remove_file(d.0.join("key.txt")).unwrap();
        assert_eq!(tree(&d.0).unwrap(), first);
        let none = Own::new().unwrap();
        assert!(tree(&none.0).is_err());
    }

    #[test]
    fn an_edit_of_the_same_size_in_the_same_moment_is_another_state() {
        let d = repo();
        let (file, index) = (d.0.join("login.ts"), d.0.join(".git/index"));
        let at = std::time::UNIX_EPOCH + std::time::Duration::from_secs(1_767_225_600);
        let age = |p: &Path| {
            let f = std::fs::File::options().write(true).open(p).unwrap();
            f.set_modified(at).unwrap();
        };
        age(&file);
        run(&d.0, &["add", "."]);
        age(&index);
        let before = tree(&d.0).unwrap();
        std::fs::write(&file, "one\nTWO\n").unwrap();
        age(&file);
        assert_ne!(tree(&d.0).unwrap(), before);
    }

    fn desk(tasks: &MemoryTasks) -> Desk<'_> {
        Desk {
            tasks,
            ledger: None,
            secrets: Vec::new(),
            now: 1000,
        }
    }
    fn pane(p: &str) -> By {
        By {
            pane: Some(p.into()),
            mark: None,
        }
    }
    /// The step begins, in a pane of its own.
    fn begins(tasks: &MemoryTasks, id: &str, n: u32) -> By {
        let mut t = tasks.get(id).unwrap();
        t.attempt = Some(Attempt {
            n,
            pane: format!("pane of {id}"),
            session: format!("{id} {n}"),
            // Known by its pane, which is enough here.
            unmarked: true,
            ..Default::default()
        });
        (t.at, t.wait) = (At::Running, None);
        tasks.put(&t).unwrap();
        pane(&format!("pane of {id}"))
    }
    /// MAIN's task with `build`, and `check` that must say yes to it.
    fn planned(dir: &Path) -> MemoryTasks {
        let tasks = MemoryTasks::default();
        let o = Open {
            id: Some("t".into()),
            goal: "A user signs in".into(),
            cwd: Some(dir.to_string_lossy().into_owned()),
            here: true,
            ..Default::default()
        };
        let chat = Attempt {
            pane: "main".into(),
            ..Default::default()
        };
        let d = desk(&tasks);
        let t = d.open(&o, &pane("main"), Some(chat), None, None).unwrap();
        let step = |id: &str| Step {
            id: id.into(),
            task: format!("do {id}"),
            ..Default::default()
        };
        let plan = Plan {
            steps: vec![
                step("build"),
                Step {
                    review: Some(ReviewOf {
                        of: "build".into(),
                        required: true,
                    }),
                    ..step("check")
                },
                step("other"),
            ],
            ..Default::default()
        };
        d.plan("t", t.rev, plan, &pane("main"), &|_| Ok(()))
            .unwrap();
        tasks
    }
    fn said(verdict: Verdict, tree: &str, findings: Vec<Finding>) -> Said {
        Said {
            id: "t/build".into(),
            verdict,
            tree: tree.into(),
            findings,
        }
    }
    fn place(line: u32) -> Finding {
        Finding {
            text: format!("An empty password is accepted ({line})"),
            blocks: true,
            proof: Proof::Place {
                file: "login.ts".into(),
                line,
            },
        }
    }

    #[test]
    fn nobody_reviews_their_own_work_nor_that_of_their_own_people() {
        let dir = repo();
        let tasks = planned(&dir.0);
        let d = desk(&tasks);
        let author = begins(&tasks, "t/build", 1);
        let other = begins(&tasks, "t/other", 1);
        let now = tree(&dir.0).unwrap();
        let yes = || said(Verdict::Passed, &now, vec![]);
        for by in [
            &author,
            &other,
            &pane("main"),
            &pane("elsewhere"),
            &By::default(),
        ] {
            assert_eq!(
                d.review(yes(), by, &now).unwrap_err().0,
                "not_yours",
                "{by:?}"
            );
        }
        // Nor in the pane where it was made.
        begins(&tasks, "t/check", 1);
        let mut check = tasks.get("t/check").unwrap();
        let had = check.attempt.clone();
        check.attempt.as_mut().unwrap().pane = "pane of t/build".into();
        tasks.put(&check).unwrap();
        assert_eq!(d.review(yes(), &author, &now).unwrap_err().0, "not_yours");
        check = tasks.get("t/check").unwrap();
        check.attempt = had;
        tasks.put(&check).unwrap();
        // MAIN does not get past the review, and the reviewer not past its word.
        let t = d
            .done("t/build", None, "it is there", &pane("main"))
            .unwrap();
        assert_eq!((t.at, t.wait.unwrap().on), (At::Waiting, On::Review));
        let reviewer = pane("pane of t/check");
        assert_eq!(
            d.done("t/check", None, "fine", &reviewer).unwrap_err().0,
            "not_ready"
        );
        let t = d.review(yes(), &reviewer, &now).unwrap();
        assert_eq!((t.at, t.result.as_deref()), (At::Done, Some("it is there")));
        assert_eq!(tasks.get("t/check").unwrap().at, At::Done);
    }

    #[test]
    fn a_verdict_on_other_files_or_without_a_proof_is_refused() {
        let dir = repo();
        let tasks = planned(&dir.0);
        let d = desk(&tasks);
        let author = begins(&tasks, "t/build", 1);
        d.done("t/build", None, "it is there", &author).unwrap();
        let by = begins(&tasks, "t/check", 1);
        let seen = tree(&dir.0).unwrap();
        std::fs::write(dir.0.join("new.ts"), "x").unwrap();
        let now = tree(&dir.0).unwrap();
        let stale = d.review(said(Verdict::Passed, &seen, vec![]), &by, &now);
        assert_eq!(stale.unwrap_err().0, "conflict");
        let bad = |verdict, proof: Option<Proof>| {
            let f = proof.map(|proof| Finding { proof, ..place(1) });
            let r = d.review(said(verdict, &now, f.into_iter().collect()), &by, &now);
            assert_eq!(r.unwrap_err().0, "invalid_params", "{verdict:?}");
        };
        let at = |file: &str, line| {
            Some(Proof::Place {
                file: file.into(),
                line,
            })
        };
        bad(Verdict::Changes, None);
        bad(Verdict::Unable, None);
        bad(Verdict::Passed, at("login.ts", 1));
        bad(Verdict::Changes, at("login.ts", 3));
        bad(Verdict::Changes, at("login.ts", 0));
        bad(Verdict::Changes, at("nowhere.ts", 1));
        bad(Verdict::Changes, at("../../etc/hosts", 1));
        let (command, output) = ("npm test".to_string(), " ".to_string());
        bad(Verdict::Changes, Some(Proof::Command { command, output }));
        let old = Artifact {
            path: "login.ts".into(),
            sha256: "00".into(),
        };
        bad(Verdict::Changes, Some(Proof::Artifact(old)));
        assert!(tasks.get("t/build").unwrap().reviews.is_empty());
        // What it could not judge is told, and passes nothing.
        let t = d
            .review(said(Verdict::Unable, &now, vec![place(1)]), &by, &now)
            .unwrap();
        assert_eq!(t.at, At::Waiting);
        assert_eq!(tasks.get("t/check").unwrap().at, At::Failed);
    }

    #[test]
    fn a_yes_is_for_the_files_it_was_said_of() {
        let dir = repo();
        let tasks = planned(&dir.0);
        let d = desk(&tasks);
        let mut now = tree(&dir.0).unwrap();
        for n in 1..=2 {
            if n == 1 {
                let author = begins(&tasks, "t/build", 1);
                d.done("t/build", None, "it is there", &author).unwrap();
            }
            let by = begins(&tasks, "t/check", n);
            d.review(said(Verdict::Passed, &now, vec![]), &by, &now)
                .unwrap();
            assert_eq!(tasks.get("t/build").unwrap().at, At::Done);
            d.passed_still(&tasks.get("t").unwrap(), &now).unwrap();
            if n == 2 {
                break;
            }
            // Somebody changes a file, and no step of the plan did.
            std::fs::write(dir.0.join("login.ts"), "three\n").unwrap();
            now = tree(&dir.0).unwrap();
            // What is refused for another reason sends nobody to work.
            let done = |rev, result| d.done_in("t", rev, result, &pane("main"), Some(&now));
            let mut t = tasks.get("t").unwrap();
            assert_eq!(done(Some(t.rev + 1), "there").unwrap_err().0, "conflict");
            assert_eq!(done(None, " ").unwrap_err().0, "invalid_params");
            assert!(done(None, "there")
                .unwrap_err()
                .1
                .contains("not over: t/other"));
            t.effects_open = vec!["E1".into()];
            t = tasks.put(&t).unwrap();
            assert!(done(None, "there").unwrap_err().1.contains("E1"));
            t.effects_open.clear();
            tasks.put(&t).unwrap();
            assert_eq!(tasks.get("t/build").unwrap().at, At::Done);
            let other = begins(&tasks, "t/other", 1);
            d.done("t/other", None, "read", &other).unwrap();
            let no = done(None, "there").unwrap_err();
            assert_eq!((no.0, no.1.contains("build")), ("not_ready", true));
            let (build, check) = (tasks.get("t/build"), tasks.get("t/check"));
            let (build, check) = (build.unwrap(), check.unwrap());
            assert_eq!(
                (build.at, build.wait.unwrap().on),
                (At::Waiting, On::Review)
            );
            assert_eq!(
                (check.at, check.wait.unwrap().on),
                (At::Interrupted, On::Steps)
            );
        }
        // What a later step changes is what the plan wants.
        let mut t = tasks.get("t").unwrap();
        t.plan.as_mut().unwrap().steps[2].writes = true;
        tasks.put(&t).unwrap();
        let other = begins(&tasks, "t/other", 2);
        let later = Desk {
            now: 2000,
            ..desk(&tasks)
        };
        later.done("t/other", None, "there", &other).unwrap();
        let done = later.done_in("t", None, "there", &pane("main"), Some("another state"));
        assert_eq!(done.unwrap().at, At::Done);
    }

    #[test]
    fn no_secret_of_a_finding_is_kept() {
        let dir = repo();
        let tasks = planned(&dir.0);
        let author = begins(&tasks, "t/build", 1);
        desk(&tasks)
            .done("t/build", None, "it is there", &author)
            .unwrap();
        let by = begins(&tasks, "t/check", 1);
        let now = tree(&dir.0).unwrap();
        let secret = "planted-9f3c1e77";
        let mut d = desk(&tasks);
        d.secrets = vec![("KEY".into(), secret.into())];
        let finding = Finding {
            text: format!("it logs {secret}"),
            blocks: true,
            proof: Proof::Command {
                command: format!("login --key {secret}"),
                output: format!("signed in with {secret}"),
            },
        };
        let t = d.review(said(Verdict::Changes, &now, vec![finding]), &by, &now);
        let t = t.unwrap();
        assert_eq!(t.reviews[0].findings.len(), 1);
        let kept = serde_json::to_string(&tasks.all().unwrap()).unwrap();
        assert!(kept.contains("it logs") && !kept.contains(secret), "{kept}");
    }

    #[test]
    fn findings_reach_the_author_and_three_times_the_same_are_enough() {
        let dir = repo();
        let tasks = planned(&dir.0);
        let d = desk(&tasks);
        for n in 1..=ROUNDS {
            let author = begins(&tasks, "t/build", n);
            d.done("t/build", None, "it is there", &author).unwrap();
            let by = begins(&tasks, "t/check", n);
            let now = tree(&dir.0).unwrap();
            // Another line and other words, the same file.
            let findings = vec![place(1 + n % 2)];
            let t = d
                .review(said(Verdict::Changes, &now, findings), &by, &now)
                .unwrap();
            let check = tasks.get("t/check").unwrap();
            assert_eq!(
                (check.at, check.wait.unwrap().on),
                (At::Interrupted, On::Steps)
            );
            // Its next session is told of them.
            let told = crate::brief::brief(None, &t, Default::default());
            assert!(told.contains("An empty password is accepted"), "{told}");
            assert!(told.contains("login.ts:"), "{told}");
            if n < ROUNDS {
                assert_eq!((t.at, t.wait), (At::Interrupted, None));
            } else {
                assert_eq!((t.at, t.wait.unwrap().on), (At::Held, On::Limit));
            }
        }
        let ids: Vec<String> = tasks
            .get("t/build")
            .unwrap()
            .reviews
            .into_iter()
            .map(|r| r.id)
            .collect();
        assert_eq!(ids, ["R1", "R2", "R3"]);
        // Something else each time is not the same.
        let one = |f: &str| Finding {
            proof: Proof::Place {
                file: f.into(),
                line: 1,
            },
            ..place(1)
        };
        let rounds = |files: [&str; 3]| {
            let all = files.map(|f| review(1, Verdict::Changes, vec![one(f)]));
            again_and_again(&all)
        };
        assert_eq!(rounds(["a", "b", "a"]), None);
        assert_eq!(rounds(["a", "a", "a"]).as_deref(), Some("a"));
    }

    #[test]
    fn a_reviewer_is_told_the_goal_the_change_and_the_state_and_not_the_way() {
        let dir = repo();
        let tasks = planned(&dir.0);
        let mut build = tasks.get("t/build").unwrap();
        build.base = Some(run(&dir.0, &["rev-parse", "HEAD"]));
        build.next = Some("I first thought of a cookie".into());
        build.result = Some("The page is there".into());
        std::fs::write(dir.0.join("login.ts"), "one\nTWO\n").unwrap();
        let state = tree(&dir.0);
        let text = told(&build, &state);
        for part in [
            "do build",
            "The page is there",
            "login.ts | 2",
            state.as_deref().unwrap(),
            "Change no file",
            build.base.as_deref().unwrap(),
        ] {
            assert!(text.contains(part), "{part} in\n{text}");
        }
        assert!(!text.contains("cookie"));
    }
}
