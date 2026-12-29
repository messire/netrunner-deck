//! Files that are written after the locks are let go: whoever changes the
//! orchestration store holds the registry of all agents, and one slow disk must
//! not hold up every chat. What is to be written is noted in memory, is read
//! from there until it is on disk, and [`Disk::flush`] writes it with no lock of
//! the server held.
//!
//! What may only happen once it is on disk goes through [`Disk::then`]: a signal
//! reaches an owner only after the result, the words and the journal it names.
//!
//! All that waits goes in one batch, each file as it is by then, in the order of
//! [`Part`]. So after a crash the files are those of some moment, or a file of a
//! later part is older than one of an earlier part, never the other way round.

use std::collections::BTreeMap;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};

/// What a file is part of, in the order of writing. An event is in the journal
/// only with its result there. It is noted as told (in the runs) only when the
/// journal has it: the replay of a host tells what is not noted, and the journal
/// takes no event twice.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Part {
    Result,
    Words,
    Journal,
    Runs,
}

/// `None`: the file is removed.
type Files = BTreeMap<(Part, PathBuf), Option<Arc<str>>>;
type Then = Box<dyn FnOnce() + Send>;
type Write = Box<dyn Fn(&Path, Option<&str>) -> io::Result<()> + Send + Sync>;

#[derive(Default)]
struct Due {
    files: Files,
    then: Vec<Then>,
    /// The batch on its way: it is read from here until it is there.
    writing: Files,
    noted: u64,
}

pub struct Disk {
    /// Else everything is written at once, by whoever notes it.
    later: AtomicBool,
    due: Mutex<Due>,
    more: Condvar,
    /// One batch at a time.
    batch: Mutex<()>,
    write: Write,
}

impl Default for Disk {
    fn default() -> Disk {
        Disk::new(Box::new(|path, text| match text {
            Some(text) => write_durably(path, text),
            None => match std::fs::remove_file(path) {
                Err(err) if err.kind() != io::ErrorKind::NotFound => Err(err),
                _ => Ok(()),
            },
        }))
    }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Disk {
    fn new(write: Write) -> Disk {
        Disk {
            later: AtomicBool::new(false),
            due: Mutex::default(),
            more: Condvar::new(),
            batch: Mutex::new(()),
            write,
        }
    }

    /// From now on nothing is written before [`Disk::flush`].
    pub fn write_later(&self) {
        self.later.store(true, Ordering::Relaxed);
    }

    pub(crate) fn put(&self, part: Part, path: PathBuf, text: String) {
        self.note(|due| drop(due.files.insert((part, path), Some(text.into()))));
    }

    pub(crate) fn remove(&self, part: Part, path: PathBuf) {
        self.note(|due| drop(due.files.insert((part, path), None)));
    }

    /// `then` is done once all that was noted before is on disk, by whoever
    /// flushes and with no lock held.
    pub fn then(&self, then: impl FnOnce() + Send + 'static) {
        self.note(|due| due.then.push(Box::new(then)));
    }

    fn note(&self, change: impl FnOnce(&mut Due)) {
        let mut due = lock(&self.due);
        change(&mut due);
        due.noted += 1;
        self.more.notify_all();
        drop(due);
        if !self.later.load(Ordering::Relaxed) {
            self.flush();
        }
    }

    /// Grows with everything that is noted: whether something was in between.
    pub fn noted(&self) -> u64 {
        lock(&self.due).noted
    }

    /// The file as it will be.
    pub(crate) fn read(&self, part: Part, path: &Path) -> Option<String> {
        {
            let key = (part, path.to_path_buf());
            let due = lock(&self.due);
            if let Some(text) = due.files.get(&key).or_else(|| due.writing.get(&key)) {
                return text.as_deref().map(str::to_string);
            }
        }
        std::fs::read_to_string(path).ok()
    }

    /// Writes all that was noted before; it is there when this returns. What
    /// could not be written stays as it was: the next change writes it whole.
    /// Never with a lock held that [`Disk::then`] may need.
    pub fn flush(&self) -> Vec<String> {
        let _one = lock(&self.batch);
        let (files, then) = {
            let mut due = lock(&self.due);
            due.writing = std::mem::take(&mut due.files);
            (due.writing.clone(), std::mem::take(&mut due.then))
        };
        let mut failed = Vec::new();
        for ((_, path), text) in &files {
            if let Err(err) = (self.write)(path, text.as_deref()) {
                failed.push(format!("{} not written: {err}", path.display()));
            }
        }
        lock(&self.due).writing.clear();
        for then in then {
            then();
        }
        failed
    }

    /// Waits until there is something to do.
    pub fn wait(&self) {
        let mut due = lock(&self.due);
        while due.files.is_empty() && due.then.is_empty() {
            due = self.more.wait(due).unwrap_or_else(PoisonError::into_inner);
        }
    }
}

/// Writes `text` so that a crash leaves the old file or the new one, never
/// a part: a synced temporary file renamed over it.
fn write_durably(path: &Path, text: &str) -> io::Result<()> {
    use std::io::Write as _;
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let tmp = path.with_extension("json.tmp");
    let mut file = std::fs::File::create(&tmp)?;
    file.write_all(text.as_bytes())?;
    file.sync_all()?;
    drop(file);
    std::fs::rename(&tmp, path)
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;
    use std::sync::mpsc;
    use std::time::{Duration, Instant};

    use super::*;
    use crate::orchestra::{Kind, Stage};
    use crate::orchestra_store::Store;
    use crate::reports::Seen;

    fn temp(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("deck-disk-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn open(dir: &Path, disk: Arc<Disk>) -> Store {
        Store::open(
            dir.join("orchestra"),
            dir.join("limits"),
            dir.join("work"),
            disk,
        )
    }

    fn later(write: Write) -> Arc<Disk> {
        let disk = Disk::new(write);
        disk.write_later();
        Arc::new(disk)
    }

    /// `text: None` too: nothing here removes a file.
    fn really(path: &Path, text: Option<&str>) -> io::Result<()> {
        write_durably(path, text.unwrap())
    }

    const EVENT: &str = "w/e/5";

    /// What the server does with the end of a worker's turn; says its number.
    fn turn_ends(s: &mut Store) -> u64 {
        let turn = s.keep_result("w", "e/5", Some("done"), false);
        // Told before: a host says again what it has.
        if s.reports.session_of(EVENT).is_none() {
            let seen = Seen {
                session: "S",
                pane: "w",
                owner: Some("m"),
            };
            let what = (turn, Kind::Completed);
            s.tell(Some(&seen), ("w", "m"), EVENT.into(), what, Some("done"));
        }
        turn
    }

    #[test]
    fn a_slow_disk_holds_up_nobody() {
        let dir = temp("slow");
        let (go, wait) = mpsc::channel::<()>();
        let (tell, writes) = mpsc::channel();
        let (wait, tell) = (Mutex::new(wait), Mutex::new(tell));
        let disk = later(Box::new(move |path, text| {
            let _ = lock(&tell).send(());
            let _ = lock(&wait).recv_timeout(Duration::from_secs(20));
            really(path, text)
        }));
        let mut s = open(&dir, Arc::clone(&disk));
        s.keep_result("a", "e/1", Some("first"), false);
        let writer = {
            let disk = Arc::clone(&disk);
            std::thread::spawn(move || disk.flush())
        };
        writes.recv().unwrap();
        // The disk is at it, for 20 s.
        let begun = Instant::now();
        assert_eq!(s.keep_result("a", "e/2", Some("second"), false), 2);
        s.set_main("m", true);
        assert_eq!(turn_ends(&mut s), 1);
        // What is on its way, and what waits, is read as if it were there.
        let text = |s: &Store, turn| s.result_of("a", turn).unwrap().text;
        assert_eq!(text(&s, 1).as_deref(), Some("first"));
        assert_eq!(text(&s, 2).as_deref(), Some("second"));
        assert_eq!(s.reports.event(EVENT).unwrap()["text"], "done");
        let before = disk.noted();
        s.user_wrote("somebody");
        assert_eq!(disk.noted(), before, "a message to a chat writes nothing");
        assert!(begun.elapsed() < Duration::from_secs(10));
        drop(go);
        assert!(writer.join().unwrap().is_empty());
        assert!(disk.flush().is_empty());
        let s = open(&dir, Arc::default());
        assert!(s.is_main("m") && text(&s, 2).as_deref() == Some("second"));
        std::fs::remove_dir_all(dir).unwrap();
    }

    fn copy(from: &Path, to: &Path) {
        std::fs::create_dir_all(to).unwrap();
        for entry in std::fs::read_dir(from).unwrap().flatten() {
            let to = to.join(entry.file_name());
            if entry.path().is_dir() {
                copy(&entry.path(), &to);
            } else {
                std::fs::copy(entry.path(), to).unwrap();
            }
        }
    }

    #[test]
    fn a_crash_between_two_files_neither_loses_nor_repeats_a_result() {
        let dir = temp("crash");
        let live = dir.join("live");
        std::fs::create_dir_all(&live).unwrap();
        let after = Arc::new(Mutex::new(0));
        let at = |n: usize| dir.join(format!("after-{n}"));
        let disk = {
            let (dir, live, after) = (dir.clone(), live.clone(), Arc::clone(&after));
            later(Box::new(move |path, text| {
                really(path, text)?;
                *lock(&after) += 1;
                copy(&live, &dir.join(format!("after-{}", lock(&after))));
                Ok(())
            }))
        };
        let mut s = open(&live, Arc::clone(&disk));
        s.adopt_owner("w", Some("m"));
        disk.flush();
        let before = *lock(&after);
        turn_ends(&mut s);
        disk.flush();
        // Then the owner is told: by then all that it may ask for is there.
        let (signal, _) = s.take_signal("m", true).unwrap();
        let (tell, told) = mpsc::channel();
        let there = live.clone();
        disk.then(move || {
            let s = open(&there, Arc::default());
            let _ = tell.send((s.result_of("w", 1).is_some(), s.reports.event(EVENT)));
            assert_eq!(s.stage_of(EVENT), Some(Stage::Recorded));
            assert!(s.due_again("m").is_empty() && s.owners_due().is_empty());
        });
        assert!(told.try_recv().is_err(), "not before the disk has it");
        disk.flush();
        let (result, words) = told.try_recv().unwrap();
        assert!(result && words.unwrap()["text"] == "done");

        let all = *lock(&after);
        assert!(
            all >= before + 4,
            "result, words, journal, runs; the signal"
        );
        for n in before..=all {
            // The next server reads what is there, and the host says it again.
            let mut s = open(&at(n), Arc::default());
            assert_eq!(turn_ends(&mut s), 1, "crash after file {n}");
            assert_eq!(s.result_of("w", 1).unwrap().text.as_deref(), Some("done"));
            assert_eq!(s.stage_of(EVENT), Some(Stage::Recorded), "lost after {n}");
            // The same signal: `claude` takes no uuid twice.
            // (One that is noted as sent is due again after a minute.)
            s.not_sent("m", &signal);
            let (again, line) = s.take_signal("m", true).unwrap();
            assert_eq!(again, signal);
            assert_eq!(line.matches(EVENT).count(), 1);
            assert!(s.take_signal("m", true).is_none());
        }
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_file_that_cannot_be_written_is_told_and_the_rest_goes_on() {
        let dir = temp("full");
        let disk = later(Box::new(|path, text| match text {
            Some("no") => Err(io::Error::other("full")),
            _ => really(path, text),
        }));
        disk.put(Part::Result, dir.join("a"), "no".into());
        disk.put(Part::Journal, dir.join("b"), "yes".into());
        let (tell, told) = mpsc::channel();
        disk.then(move || tell.send(()).unwrap());
        assert_eq!(disk.flush().len(), 1);
        assert!(told.recv_timeout(Duration::ZERO).is_ok());
        assert_eq!(disk.read(Part::Journal, &dir.join("b")).unwrap(), "yes");
        assert_eq!(disk.read(Part::Result, &dir.join("a")), None);
        std::fs::remove_dir_all(dir).unwrap();
    }
}
