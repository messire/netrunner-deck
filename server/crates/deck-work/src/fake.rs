//! The boundaries of this crate in memory, for the tests of others.

use std::collections::BTreeMap;
use std::sync::{Mutex, PoisonError};

use crate::policy::{Class, Decision, Policy, Questions, What, Who};
use crate::route::{Candidate, Facts, Need, Rejected, Routed, Way};
use crate::task::{StoreError, Task, Tasks};

/// Tasks in memory. `full`: the disk is, and nothing is kept.
#[derive(Default)]
pub struct MemoryTasks {
    kept: Mutex<BTreeMap<String, Task>>,
    pub full: std::sync::atomic::AtomicBool,
}

impl Tasks for MemoryTasks {
    fn all(&self) -> Result<Vec<Task>, StoreError> {
        let kept = self.kept.lock().unwrap_or_else(PoisonError::into_inner);
        Ok(kept.values().cloned().collect())
    }
    fn get(&self, id: &str) -> Result<Task, StoreError> {
        let kept = self.kept.lock().unwrap_or_else(PoisonError::into_inner);
        kept.get(id).cloned().ok_or(StoreError::Missing)
    }
    fn put(&self, task: &Task) -> Result<Task, StoreError> {
        if self.full.load(std::sync::atomic::Ordering::Relaxed) {
            return Err(StoreError::Disk("no space left".into()));
        }
        if task.id.is_empty() {
            return Err(StoreError::Invalid("a task needs an id".into()));
        }
        let mut kept = self.kept.lock().unwrap_or_else(PoisonError::into_inner);
        let rev = kept.get(&task.id).map_or(0, |t| t.rev);
        if rev != task.rev {
            return Err(StoreError::Stale { rev });
        }
        let task = Task {
            rev: rev + 1,
            ..task.clone()
        };
        kept.insert(task.id.clone(), task.clone());
        Ok(task)
    }
}

/// The policy there is without a file: everything goes, nothing is asked.
pub struct Allows;

impl Policy for Allows {
    fn decide(&self, _: &Who, _: &What) -> Decision {
        Decision::ALLOWED
    }
    fn class_of(&self, _: &str) -> Option<Class> {
        None
    }
    fn questions(&self, _: &Who) -> Questions {
        Questions::Card
    }
}

/// A policy that denies all and says why.
pub struct Denies(pub String);

impl Policy for Denies {
    fn decide(&self, _: &Who, _: &What) -> Decision {
        Decision::Denied {
            why: self.0.clone(),
            instead: None,
        }
    }
    fn class_of(&self, _: &str) -> Option<Class> {
        Some(Class::Private)
    }
    fn questions(&self, _: &Who) -> Questions {
        Questions::Card
    }
}

/// A router that takes the first way the policy allows ([`crate::route::Route`]).
pub fn first(_: &Need, all: &[Candidate], _: &Facts, _: u64) -> Routed {
    let mut rejected = Vec::new();
    for c in all {
        if c.policy.allowed() {
            let way = Way::Pick {
                choice: c.choice.clone(),
                why: vec!["the first one".into()],
            };
            return Routed { way, rejected };
        }
        rejected.push(Rejected {
            choice: c.choice.clone(),
            why: "the policy".into(),
        });
    }
    let why = vec!["none is allowed".into()];
    Routed {
        way: Way::Never { why },
        rejected,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_old_rev_is_refused() {
        let tasks = MemoryTasks::default();
        let new = Task {
            id: "t".into(),
            ..Default::default()
        };
        let first = tasks.put(&new).unwrap();
        assert_eq!(first.rev, 1);
        assert_eq!(tasks.put(&new), Err(StoreError::Stale { rev: 1 }));
        assert_eq!(tasks.put(&first).unwrap().rev, 2);
        tasks.full.store(true, std::sync::atomic::Ordering::Relaxed);
        assert!(matches!(tasks.put(&first), Err(StoreError::Disk(_))));
    }
}
