//! The tasks on disk: `<data>/tasks/<id>.json`, each written whole, for the
//! user alone. One server has the folder; what it reads at its start it keeps
//! in memory, and nothing is there that is not on disk.

use std::collections::BTreeMap;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard, PoisonError};

use deck_constructs::ledger::{private, sync_dir};

use crate::task::{file_name, StoreError, Task, Tasks};

/// The form of the file. A newer one is left alone.
pub const V: u32 = 1;

pub struct FileTasks {
    dir: PathBuf,
    kept: Mutex<BTreeMap<String, Task>>,
    /// Files that hold no task this server can read, and why: never written over.
    broken: Vec<(PathBuf, String)>,
}

fn read(path: &Path) -> Result<Task, String> {
    let text = std::fs::read(path).map_err(|e| e.to_string())?;
    let task: Task = serde_json::from_slice(&text).map_err(|e| e.to_string())?;
    if task.v > V {
        return Err(format!("a newer server wrote it (v{})", task.v));
    }
    if path.file_name() != Some(file_name(&task.id).as_ref()) {
        return Err(format!("it holds another task: {}", task.id));
    }
    Ok(task)
}

impl FileTasks {
    /// No folder: no tasks. One that cannot be read is an error, not "none".
    pub fn open(dir: PathBuf) -> Result<FileTasks, String> {
        let (mut kept, mut broken) = (BTreeMap::new(), Vec::new());
        match std::fs::read_dir(&dir) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(format!("{}: {e}", dir.display())),
            Ok(all) => {
                for e in all {
                    let path = e.map_err(|e| format!("{}: {e}", dir.display()))?.path();
                    // The rest is of writes that were cut: the old file holds.
                    if path.extension().is_none_or(|x| x != "json") {
                        continue;
                    }
                    match read(&path) {
                        Ok(task) => drop(kept.insert(task.id.clone(), task)),
                        Err(why) => broken.push((path, why)),
                    }
                }
            }
        }
        Ok(FileTasks {
            dir,
            kept: Mutex::new(kept),
            broken,
        })
    }

    pub fn broken(&self) -> &[(PathBuf, String)] {
        &self.broken
    }

    fn kept(&self) -> MutexGuard<'_, BTreeMap<String, Task>> {
        self.kept.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn write(&self, task: &Task) -> std::io::Result<()> {
        if !self.dir.is_dir() {
            std::fs::create_dir_all(&self.dir)?;
            private(&self.dir, 0o700)?;
        }
        let path = self.dir.join(file_name(&task.id));
        whole(&path, &serde_json::to_vec_pretty(task)?)
    }
}

/// The old file or the new one, never a part; on disk when it returns.
pub(crate) fn whole(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let new = path.with_extension("new");
    let mut f = std::fs::File::create(&new)?;
    private(&new, 0o600)?;
    f.write_all(bytes)?;
    f.sync_all()?;
    drop(f);
    std::fs::rename(&new, path)?;
    path.parent().map_or(Ok(()), sync_dir)
}

impl Tasks for FileTasks {
    fn all(&self) -> Result<Vec<Task>, StoreError> {
        Ok(self.kept().values().cloned().collect())
    }

    fn get(&self, id: &str) -> Result<Task, StoreError> {
        if let Some(t) = self.kept().get(id) {
            return Ok(t.clone());
        }
        let path = self.dir.join(file_name(id));
        match self.broken.iter().find(|(p, _)| *p == path) {
            Some((_, why)) => Err(StoreError::Disk(format!("{}: {why}", path.display()))),
            None => Err(StoreError::Missing),
        }
    }

    fn put(&self, task: &Task) -> Result<Task, StoreError> {
        let name = file_name(&task.id);
        if task.id.is_empty() || name.len() > 200 {
            return Err(StoreError::Invalid(format!("no task's id: {}", task.id)));
        }
        let path = self.dir.join(&name);
        if let Some((_, why)) = self.broken.iter().find(|(p, _)| *p == path) {
            return Err(StoreError::Disk(format!("{}: {why}", path.display())));
        }
        let mut kept = self.kept();
        let rev = kept.get(&task.id).map_or(0, |t| t.rev);
        if rev != task.rev {
            return Err(StoreError::Stale { rev });
        }
        if rev == 0
            && kept
                .keys()
                // On some file systems two that differ in case only are one.
                .any(|k| file_name(k).eq_ignore_ascii_case(&name))
        {
            let why = format!("{} is too much like another task's id", task.id);
            return Err(StoreError::Invalid(why));
        }
        let task = Task {
            v: V,
            rev: rev + 1,
            ..task.clone()
        };
        self.write(&task)
            .map_err(|e| StoreError::Disk(format!("{}: {e}", path.display())))?;
        kept.insert(task.id.clone(), task.clone());
        Ok(task)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Dir(PathBuf);
    impl Drop for Dir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
    fn dir() -> Dir {
        Dir(std::env::temp_dir().join(format!("deck-tasks-{}", deck_constructs::runs::random())))
    }
    fn task(id: &str) -> Task {
        Task {
            id: id.into(),
            title: "one".into(),
            ..Default::default()
        }
    }

    #[test]
    fn a_write_cut_anywhere_leaves_the_old_task_or_the_new_one() {
        let d = dir();
        let tasks = FileTasks::open(d.0.clone()).unwrap();
        let old = tasks.put(&task("t/a")).unwrap();
        let path = d.0.join("t_a.json");
        let before = std::fs::read(&path).unwrap();
        let two = Task {
            title: "two".into(),
            ..old.clone()
        };
        let new = tasks.put(&two).unwrap();
        assert_eq!((new.rev, new.v), (2, V));
        let after = std::fs::read(&path).unwrap();
        drop(tasks);
        for cut in 0..=after.len() {
            std::fs::write(&path, &before).unwrap();
            std::fs::write(path.with_extension("new"), &after[..cut]).unwrap();
            let again = FileTasks::open(d.0.clone()).unwrap();
            assert_eq!(again.get("t/a"), Ok(old.clone()));
            assert!(again.broken().is_empty());
        }
        std::fs::rename(path.with_extension("new"), &path).unwrap();
        let again = FileTasks::open(d.0.clone()).unwrap();
        assert_eq!(again.get("t/a"), Ok(new.clone()));
        // Whoever read it before that write is told so, and changes nothing.
        assert_eq!(again.put(&old), Err(StoreError::Stale { rev: 2 }));
        assert_eq!(again.get("t/a"), Ok(new));
    }

    #[test]
    fn an_id_never_leads_out_of_the_folder_and_two_never_share_a_file() {
        let d = dir();
        let tasks = FileTasks::open(d.0.join("tasks")).unwrap();
        for id in ["..", "../x", r"..\y", "a/../../b", "C:/z", "bot/b/../k"] {
            tasks.put(&task(id)).unwrap();
            assert_eq!(tasks.get(id).unwrap().id, id);
        }
        // One file where names do not differ by case.
        tasks.put(&task("Ab")).unwrap();
        let same = tasks.put(&task("aB"));
        assert!(matches!(same, Err(StoreError::Invalid(_))));
        let there: Vec<_> = std::fs::read_dir(&d.0).unwrap().flatten().collect();
        assert_eq!(there.len(), 1, "{there:?}");
        assert!(matches!(
            tasks.put(&task("a_______b")),
            Err(StoreError::Invalid(_))
        ));
        for bad in ["".to_string(), "x".repeat(300)] {
            assert!(matches!(
                tasks.put(&task(&bad)),
                Err(StoreError::Invalid(_))
            ));
        }
        assert_eq!(FileTasks::open(d.0.join("tasks")).unwrap().kept().len(), 7);
    }

    #[test]
    fn a_file_that_cannot_be_read_is_named_and_not_written_over() {
        let d = dir();
        std::fs::create_dir_all(&d.0).unwrap();
        let of_later = r#"{"v": 99, "id": "later"}"#;
        for (name, text) in [
            ("half", "{\"id\":"),
            ("later", of_later),
            ("other", r#"{"id":"x"}"#),
        ] {
            std::fs::write(d.0.join(format!("{name}.json")), text).unwrap();
        }
        let tasks = FileTasks::open(d.0.clone()).unwrap();
        assert_eq!(tasks.broken().len(), 3);
        assert_eq!(tasks.get("nobody"), Err(StoreError::Missing));
        assert!(matches!(tasks.get("half"), Err(StoreError::Disk(_))));
        assert!(matches!(
            tasks.put(&task("later")),
            Err(StoreError::Disk(_))
        ));
        assert_eq!(
            std::fs::read_to_string(d.0.join("later.json")).unwrap(),
            of_later
        );
        // Where nothing can be written, nothing is kept either.
        let file = d.0.join("half.json");
        let none = FileTasks {
            dir: file.join("tasks"),
            kept: Mutex::default(),
            broken: Vec::new(),
        };
        assert!(matches!(none.put(&task("t")), Err(StoreError::Disk(_))));
        assert_eq!(none.get("t"), Err(StoreError::Missing));
    }
}
