//! The holds of tasks (ADR 0018): `Book` on disk, with the life of a bot's
//! hold. An attempt outlives the server, so a new start changes nothing here:
//! what was allowed is still allowed, and what was told was told.

use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};

use serde_json::Value;

use super::call::{effective, has_secret, same_deed, write_private, Key};
use super::{answered, cut, real, Goes, Hold, Kind, State, Status};
use super::{CALL_MAX, CLOSED_KEPT, FILE, OPEN_MAX, SECRET};
use crate::book::{self, Answer, Ask, Book, Said, Shown, Subject};

/// The folder under the server's data that has them.
pub const FOLDER: &str = "task-holds";
/// So much of a file that a command names goes into its digest; a larger one
/// counts by its size and time.
const SCRIPT_MAX: u64 = 4 * 1024 * 1024;

/// The files a call names, `(tool, input, cwd)`. `Err`: one it runs is not there.
pub type Names = fn(&str, &Value, &str) -> Result<Vec<String>, String>;

/// The values the server knows as secrets by now, each with its name.
pub type Secrets = fn() -> Vec<(String, String)>;

/// An answer of the user that its attempt has not heard.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Untold {
    pub hold: String,
    pub seq: u64,
    pub text: String,
}

pub struct TaskBook {
    names: Names,
    secrets: Secrets,
    path: PathBuf,
    key: Key,
    state: Mutex<State>,
}

impl TaskBook {
    /// `data`: the server's data folder. A file that cannot be read is no empty
    /// one: what the user declined would be forgotten.
    pub fn open(data: &Path, names: Names) -> Result<TaskBook, String> {
        let root = data.join(FOLDER);
        std::fs::create_dir_all(&root).map_err(|e| format!("{}: {e}", root.display()))?;
        let path = root.join(FILE);
        let at = |e: String| format!("{}: {e}", path.display());
        let state = match std::fs::read(&path) {
            Ok(b) => serde_json::from_slice(&b).map_err(|e| at(e.to_string()))?,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => State::default(),
            Err(e) => return Err(at(e.to_string())),
        };
        Ok(TaskBook {
            names,
            secrets: Vec::new,
            key: Key::open(&root)?,
            state: Mutex::new(state),
            path,
        })
    }

    /// A call with one of these values is not kept.
    pub fn knowing(self, secrets: Secrets) -> TaskBook {
        TaskBook { secrets, ..self }
    }

    /// The digest of a call and of the files it names: a grant for `sh x.sh`
    /// does not fit another `x.sh`. `Err`: what would run cannot be found, so
    /// nobody can be asked about it.
    pub fn digest(&self, tool: &str, cwd: Option<&str>, input: &Value) -> Result<String, String> {
        let (cwd, mut input) = (real(cwd), effective(tool, input));
        let names = (self.names)(tool, &input, &cwd)?;
        let files = names.iter().map(|n| hashed(n));
        let files = files.collect::<Result<Vec<Value>, String>>()?;
        if let (false, Some(all)) = (files.is_empty(), input.as_object_mut()) {
            all.insert("\u{0}files".into(), files.into());
        }
        Ok(self.key.digest(tool, &cwd, &input))
    }

    /// Changes the list; what is not on disk did not happen.
    fn change<T>(&self, f: impl FnOnce(&mut State) -> Result<T, String>) -> Result<T, String> {
        let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        let was = state.holds.clone();
        let last = state.last;
        let out = f(&mut state).and_then(|out| {
            let mut over = state.holds.iter().filter(|h| !h.matters()).count();
            state.holds.retain(|h| {
                let goes = !h.matters() && h.state != Status::Declined && over > CLOSED_KEPT;
                over -= usize::from(goes);
                !goes
            });
            let text = serde_json::to_vec(&*state).map_err(|e| e.to_string())?;
            write_private(&self.path, &text)
                .map_err(|e| format!("{}: {e}", self.path.display()))?;
            Ok(out)
        });
        if out.is_err() {
            (state.holds, state.last) = (was, last);
        }
        out
    }

    /// The task is over: nobody waits for an answer, and no grant is left.
    pub fn withdraw(&self, task: &str) -> Result<(), String> {
        self.change(|s| {
            s.holds
                .retain(|h| h.task.as_deref() != Some(task) || h.state != Status::Declined);
            for h in s
                .holds
                .iter_mut()
                .filter(|h| h.task.as_deref() == Some(task))
            {
                h.goes = Goes::default();
                if h.open() || h.state == Status::Allowed {
                    h.turn(Status::Withdrawn);
                }
            }
            Ok(())
        })
    }

    /// What the agent advises, and what waits meanwhile.
    pub fn advise(
        &self,
        task: &str,
        id: &str,
        advice: Option<&str>,
        consequence: Option<&str>,
    ) -> Result<Shown, String> {
        self.change(|s| {
            let mut all = s.holds.iter_mut();
            let h = all.find(|h| h.id == id && h.task.as_deref() == Some(task));
            let h = h
                .filter(|h| h.open())
                .ok_or(format!("this task has no open hold {id}"))?;
            for (had, said) in [(&mut h.advice, advice), (&mut h.consequence, consequence)] {
                if let Some(said) = said {
                    *had = Some(cut(said, &(self.secrets)()));
                }
            }
            h.seq += 1;
            Ok(shown(h))
        })
    }

    /// What this attempt has to hear and has not, in the words its session
    /// reads. After it was sent: [`TaskBook::was_told`].
    pub fn untold(&self, subject: &Subject) -> Vec<Untold> {
        let Subject::Task { task, attempt } = subject else {
            return Vec::new();
        };
        let state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        let its = state.holds.iter().filter(|h| h.task.as_ref() == Some(task));
        its.filter(|h| h.goes.tell && h.goes.told_in.as_ref() != Some(attempt))
            .map(|h| Untold {
                hold: h.id.clone(),
                seq: h.seq,
                text: answered(h),
            })
            .collect()
    }

    /// This attempt was told these. One that changed meanwhile is still to be told.
    pub fn was_told(&self, subject: &Subject, these: &[Untold]) -> Result<(), String> {
        let Subject::Task { attempt, .. } = subject else {
            return Ok(());
        };
        if these.is_empty() {
            return Ok(());
        }
        self.change(|s| {
            let told = |h: &&mut Hold| these.iter().any(|t| t.hold == h.id && t.seq == h.seq);
            let its = s.holds.iter_mut().filter(told);
            its.for_each(|h| h.goes.told_in = Some(attempt.clone()));
            Ok(())
        })
    }

    fn tells<T>(&self, subject: &Subject, of: impl Fn(&Hold) -> T) -> Vec<T> {
        let Subject::Task { task, attempt } = subject else {
            return Vec::new();
        };
        let done = self.change(|s| {
            let mut out = Vec::new();
            for h in &mut s.holds {
                let told = h.goes.told_in.as_ref() == Some(attempt);
                if h.task.as_ref() == Some(task) && h.goes.tell && !told {
                    h.goes.told_in = Some(attempt.clone());
                    out.push(of(h));
                }
            }
            Ok(out)
        });
        done.unwrap_or_else(|e| {
            eprintln!("{e}");
            Vec::new()
        })
    }
}

/// A file's name with a hash of what is in it.
fn hashed(name: &str) -> Result<Value, String> {
    use sha2::{Digest, Sha256};
    let at = |e: std::io::Error| format!("{name}: {e}");
    let meta = std::fs::metadata(name).map_err(at)?;
    let of = if meta.len() <= SCRIPT_MAX {
        let hash = Sha256::digest(std::fs::read(name).map_err(at)?);
        hash.iter().map(|b| format!("{b:02x}")).collect()
    } else {
        format!("{} {:?}", meta.len(), meta.modified().ok())
    };
    Ok(serde_json::json!([name, of]))
}

fn shown(h: &Hold) -> Shown {
    Shown {
        id: h.id.clone(),
        subject: Subject::Task {
            task: h.task.clone().unwrap_or_default(),
            attempt: h.run.clone(),
        },
        kind: match h.kind {
            Kind::Call => book::Kind::Call,
            Kind::Question => book::Kind::Question,
            Kind::Limit => book::Kind::Limit,
        },
        tool: h.tool.clone(),
        call: h.call.clone(),
        cwd: h.cwd.clone(),
        digest: h.digest.clone(),
        rule: h.rule.clone(),
        risk: h.risk.clone(),
        advice: h.advice.clone(),
        consequence: h.consequence.clone(),
        at_ms: h.at_ms,
        state: match h.state {
            Status::Open => book::State::Open,
            Status::Later => book::State::Later,
            Status::Allowed => book::State::Allowed,
            Status::Spent => book::State::Spent,
            Status::MaybeRan => book::State::MaybeRan,
            Status::Declined => book::State::Declined,
            Status::Replied => book::State::Replied,
            Status::Withdrawn => book::State::Withdrawn,
            Status::Stale => book::State::Stale,
        },
        seq: h.seq,
        text: h.text.clone(),
        until_ms: h.until_ms,
    }
}

impl Book for TaskBook {
    fn put(&self, ask: &Ask, now: u64) -> Result<Said, String> {
        let Subject::Task { task, attempt } = &ask.subject else {
            return Err("a bot's holds are its engine's".into());
        };
        let kind = match ask.kind {
            book::Kind::Call => Kind::Call,
            book::Kind::Question => Kind::Question,
            book::Kind::Limit => Kind::Limit,
        };
        let input = effective(&ask.tool, &ask.call);
        if has_secret(&input, &(self.secrets)()) {
            return Err(SECRET.into());
        }
        if input.to_string().len() > CALL_MAX {
            return Err("It is too large to be held: put what it carries into a file.".into());
        }
        self.change(|s| {
            let mine = |h: &Hold| h.task.as_ref() == Some(task) && h.kind == kind;
            let same = |h: &Hold| match kind {
                Kind::Call => h.digest == ask.digest,
                _ => h.open() && h.call == input,
            };
            let mut before = None;
            for h in s.holds.iter_mut().rev().filter(|h| mine(h) && same(h)) {
                let changed = h.rule != ask.rule || h.risk != ask.risk;
                match h.state {
                    Status::Allowed if changed => {
                        h.goes = Goes::default();
                        h.turn(Status::Stale);
                    }
                    Status::Allowed => {
                        h.spend(attempt.clone(), false, now);
                        return Ok(Said::Goes);
                    }
                    Status::Open | Status::Later => {
                        h.run = attempt.clone();
                        if changed {
                            (h.rule, h.risk) = (ask.rule.clone(), ask.risk.clone());
                            h.seq += 1;
                        }
                        return Ok(Said::Waits(h.id.clone()));
                    }
                    Status::Declined => return Ok(Said::No(h.text.clone())),
                    _ => {}
                }
                before.get_or_insert(h.id.clone());
            }
            // The same deed in other words, or by another tool.
            let declined = s.holds.iter().rev().find(|h| {
                kind == Kind::Call
                    && mine(h)
                    && h.state == Status::Declined
                    && same_deed((&h.rule, &h.call), (&ask.rule, &input))
            });
            if let Some(h) = declined {
                return Ok(Said::No(h.text.clone()));
            }
            if s.holds.iter().filter(|h| mine(h) && h.open()).count() >= OPEN_MAX {
                return Err("Too much of this task waits for the user already.".into());
            }
            s.last += 1;
            let id = format!("H-{}", s.last);
            s.holds.push(Hold {
                id: id.clone(),
                task: Some(task.clone()),
                run: attempt.clone(),
                kind,
                tool: ask.tool.clone(),
                call: input,
                cwd: ask.cwd.as_deref().map(|c| real(Some(c))),
                digest: ask.digest.clone(),
                rule: ask.rule.clone(),
                risk: ask.risk.clone(),
                at_ms: now,
                seq: 1,
                before,
                ..Default::default()
            });
            Ok(Said::Waits(id))
        })
    }

    fn answer(&self, id: &str, seq: u64, answer: &Answer, _now: u64) -> Result<Shown, String> {
        let done = self.change(|s| {
            let h = s.holds.iter_mut().find(|h| h.id == id);
            let h = h.ok_or(format!("there is no hold {id}"))?;
            if !h.open() {
                return Err(format!("{id} is answered already: {}", h.state.word()));
            }
            if h.seq != seq {
                return Err(format!("{id} changed meanwhile: read it again"));
            }
            let call = h.kind == Kind::Call;
            if *answer == Answer::AllowOnce && !call {
                return Err(format!("{id} is a question: reply to it, or decline"));
            }
            if *answer == Answer::AllowOnce
                && self.digest(&h.tool, h.cwd.as_deref(), &h.call).as_ref() != Ok(&h.digest)
            {
                // Its folder or a script is another one than the user was shown.
                h.turn(Status::Stale);
                h.tell();
                return Ok(None);
            }
            let said = |t: &str| Some(cut(t, &(self.secrets)())).filter(|t| !t.is_empty());
            let (state, text, until_ms) = match answer {
                Answer::AllowOnce => (Status::Allowed, None, None),
                Answer::Decline { text } => {
                    (Status::Declined, text.as_deref().and_then(said), None)
                }
                Answer::Reply { text } => (Status::Replied, said(text), None),
                Answer::Later { until_ms } => (Status::Later, None, *until_ms),
            };
            if state == Status::Replied && text.is_none() {
                return Err("a reply needs its text".into());
            }
            h.turn(state);
            (h.text, h.until_ms) = (text, until_ms);
            if state != Status::Later {
                h.tell();
            }
            Ok(Some(shown(h)))
        })?;
        done.ok_or(format!(
            "{id} cannot be allowed any more: its folder or a file it runs changed. If the work still needs it, it is asked anew"
        ))
    }

    fn open(&self, task: Option<&str>) -> Vec<Shown> {
        let state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        let of = |h: &&Hold| h.open() && (task.is_none() || h.task.as_deref() == task);
        state.holds.iter().filter(of).map(shown).collect()
    }

    fn tell(&self, subject: &Subject) -> Vec<Shown> {
        self.tells(subject, shown)
    }

    fn over(&self, subject: &Subject, cut: bool) -> Result<(), String> {
        let Subject::Task { attempt, .. } = subject else {
            return Ok(());
        };
        self.change(|s| {
            for h in &mut s.holds {
                if h.goes.told_in.as_ref() == Some(attempt) {
                    (h.goes.told_in, h.goes.tell) = (None, cut);
                }
                if h.goes.spent_by.as_ref() == Some(attempt) && !h.goes.ran {
                    h.ended(cut);
                }
            }
            Ok(())
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    struct Dir(PathBuf);
    impl Dir {
        fn new(name: &str) -> Dir {
            let dir =
                std::env::temp_dir().join(format!("deck-task-holds-{name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            Dir(dir)
        }
        fn book(&self) -> TaskBook {
            TaskBook::open(&self.0, names).unwrap()
        }
    }
    impl Drop for Dir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    /// The one script these tests run, if the command has it.
    fn names(_: &str, input: &Value, cwd: &str) -> Result<Vec<String>, String> {
        let runs = input["command"]
            .as_str()
            .is_some_and(|c| c.contains("merge.sh"));
        Ok(Vec::from_iter(runs.then(|| format!("{cwd}/merge.sh"))))
    }

    fn attempt(n: u32) -> Subject {
        Subject::Task {
            task: "t".into(),
            attempt: format!("t/a{n}"),
        }
    }

    fn call(book: &TaskBook, dir: &Dir, n: u32, command: &str) -> Ask {
        let (cwd, call) = (dir.0.to_str().unwrap(), json!({ "command": command }));
        Ask {
            subject: attempt(n),
            kind: book::Kind::Call,
            tool: "Bash".into(),
            digest: book.digest("Bash", Some(cwd), &call).unwrap(),
            call,
            cwd: Some(cwd.into()),
            rule: "merge".into(),
            risk: "merges a pull request".into(),
        }
    }

    const MERGE: &str = "gh pr merge 12";

    #[test]
    fn a_grant_survives_a_restart_and_is_used_once() {
        let d = Dir::new("restart");
        let book = d.book();
        let ask = call(&book, &d, 1, MERGE);
        assert_eq!(book.put(&ask, 1), Ok(Said::Waits("H-1".into())));
        assert_eq!(
            book.put(&ask, 2),
            Ok(Said::Waits("H-1".into())),
            "the same question"
        );
        assert!(
            book.answer("H-1", 9, &Answer::AllowOnce, 3).is_err(),
            "another state"
        );
        book.answer("H-1", 1, &Answer::AllowOnce, 3).unwrap();
        assert!(book.answer("H-1", 1, &Answer::AllowOnce, 3).is_err());
        let book = d.book();
        assert_eq!(
            book.put(&call(&book, &d, 1, "gh pr merge 12 --admin"), 4),
            Ok(Said::Waits("H-2".into()))
        );
        assert_eq!(book.put(&ask, 5), Ok(Said::Goes));
        let book = d.book();
        assert_eq!(book.put(&ask, 6), Ok(Said::Waits("H-3".into())));
    }

    #[test]
    fn an_answer_given_while_the_attempt_was_cut_reaches_the_next_one() {
        let d = Dir::new("cut");
        let book = d.book();
        book.put(&call(&book, &d, 1, MERGE), 1).unwrap();
        book.over(&attempt(1), true).unwrap();
        book.answer("H-1", 1, &Answer::AllowOnce, 2).unwrap();
        let told = book.untold(&attempt(2));
        assert!(told.len() == 1 && told[0].text.contains(MERGE), "{told:?}");
        // It could not be sent: it is still to be told.
        assert_eq!(book.untold(&attempt(2)), told);
        book.was_told(&attempt(2), &told).unwrap();
        assert!(book.untold(&attempt(2)).is_empty());
        assert!(book.tell(&attempt(2)).is_empty(), "once");
        // That one was cut before it did anything: the third hears it too.
        book.over(&attempt(2), true).unwrap();
        assert_eq!(book.tell(&attempt(3)).len(), 1);
        assert_eq!(book.put(&call(&book, &d, 3, MERGE), 3), Ok(Said::Goes));
        // Let through, then cut: nobody knows, and it is not repeated blindly.
        book.over(&attempt(3), true).unwrap();
        let told = book.tell(&attempt(4));
        assert_eq!(told[0].state, book::State::MaybeRan);
        assert_eq!(
            book.put(&call(&book, &d, 4, MERGE), 4),
            Ok(Said::Waits("H-2".into()))
        );
    }

    #[test]
    fn a_changed_script_asks_anew() {
        let d = Dir::new("script");
        let script = d.0.join("merge.sh");
        std::fs::write(&script, "gh pr merge 12").unwrap();
        let book = d.book();
        book.put(&call(&book, &d, 1, "sh ./merge.sh"), 1).unwrap();
        book.answer("H-1", 1, &Answer::AllowOnce, 2).unwrap();
        std::fs::write(&script, "gh pr merge 12 13 14").unwrap();
        assert_eq!(
            book.put(&call(&book, &d, 1, "sh ./merge.sh"), 3),
            Ok(Said::Waits("H-2".into()))
        );
        // Changed after it was asked and before the answer: the user saw another.
        std::fs::write(&script, "rm -rf .").unwrap();
        assert!(book
            .answer("H-2", 1, &Answer::AllowOnce, 4)
            .unwrap_err()
            .contains("changed"));
        assert_eq!(book.open(Some("t")).len(), 0);
    }

    #[test]
    fn a_script_that_is_not_there_is_not_asked_about() {
        let d = Dir::new("gone");
        let book = TaskBook::open(&d.0, |_, _, _| Err("the script x.sh is not there".into()));
        let call = json!({ "command": "sh x.sh" });
        assert!(book.unwrap().digest("Bash", None, &call).is_err());
        // Named, and gone before it was read.
        let book = TaskBook::open(&d.0, |_, _, cwd| Ok(vec![format!("{cwd}/none")])).unwrap();
        assert!(book.digest("Bash", d.0.to_str(), &call).is_err());
    }

    #[test]
    fn a_no_holds_for_every_form_until_the_task_is_over() {
        let d = Dir::new("no");
        let book = d.book();
        book.put(&call(&book, &d, 1, MERGE), 1).unwrap();
        let no = Answer::Decline {
            text: Some("not now".into()),
        };
        book.answer("H-1", 1, &no, 2).unwrap();
        for form in [MERGE, "cd x && gh pr merge 12 --admin"] {
            assert_eq!(
                book.put(&call(&book, &d, 2, form), 3),
                Ok(Said::No(Some("not now".into())))
            );
        }
        book.put(&call(&book, &d, 2, "gh pr merge 13"), 4).unwrap();
        book.withdraw("t").unwrap();
        assert!(
            book.open(None).is_empty() && book.answer("H-2", 1, &Answer::AllowOnce, 5).is_err()
        );
    }

    #[test]
    fn what_is_not_on_disk_was_not_allowed() {
        let d = Dir::new("disk");
        let book = d.book();
        let ask = call(&book, &d, 1, MERGE);
        book.put(&ask, 1).unwrap();
        book.answer("H-1", 1, &Answer::AllowOnce, 2).unwrap();
        // A folder in its place: nothing can be written.
        std::fs::remove_dir_all(d.0.join(FOLDER)).unwrap();
        assert!(book.put(&ask, 3).is_err());
        std::fs::create_dir_all(d.0.join(FOLDER)).unwrap();
        assert_eq!(
            book.put(&ask, 4),
            Ok(Said::Goes),
            "the grant is still there"
        );
        std::fs::write(d.0.join(FOLDER).join(FILE), "{").unwrap();
        assert!(
            TaskBook::open(&d.0, names).is_err(),
            "a broken file is no empty one"
        );
        let secret = call(
            &book,
            &d,
            1,
            "deploy https://x:ghp_0123456789abcdefghij@github.com/a/b",
        );
        assert!(book.put(&secret, 5).is_err());
    }
}
