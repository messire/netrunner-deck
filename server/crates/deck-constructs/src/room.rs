//! The node's places, for bots and for tasks (`turn::Room`, ADR 0018). Bots
//! are started by `queue::fill`, tasks by whoever keeps them; each counts what
//! the other has on its way, and the one whose turn comes first by
//! `turn::weight` gets the next place. Without a task nothing here says a word.

use std::path::Path;
use std::sync::{Mutex, MutexGuard, PoisonError};

use crate::engine::Engine;
use crate::turn::{Full, Room, Want};

/// A task that wants a place asks again well within this; then it is forgotten.
const ASKED_MS: u64 = 60_000;

/// Taken after the engine's lock, never before; nothing is taken under it.
#[derive(Default)]
pub(crate) struct Places(Mutex<Inner>);

#[derive(Default)]
struct Inner {
    inside: Vec<Inside>,
    /// Tasks that found no place, and when they asked last.
    tasks: Vec<(Want, u64)>,
    /// Bots that found none at the last look, with their weight.
    bots: Vec<(String, u64)>,
}

struct Inside {
    want: Want,
    /// Its session counts as a worker by itself.
    began: bool,
}

impl Inner {
    fn coming(&self) -> usize {
        self.inside.iter().filter(|i| !i.began).count()
    }
    fn writer(&self, folder: &str) -> Option<&str> {
        let writes = |i: &&Inside| i.want.writes.as_deref().is_some_and(|w| same(w, folder));
        self.inside.iter().find(writes).map(|i| &*i.want.who)
    }
    fn tasks_before(&self, weight: u64, now: u64) -> impl Iterator<Item = &str> {
        let first =
            move |(w, at): &&(Want, u64)| w.weight > weight && now.saturating_sub(*at) < ASKED_MS;
        self.tasks.iter().filter(first).map(|(w, _)| &*w.who)
    }
}

/// Is it the same folder, by whatever way it is named?
fn same(a: &str, b: &str) -> bool {
    let real = |p| std::fs::canonicalize(Path::new(p)).ok();
    a == b || real(a).is_some_and(|a| real(b) == Some(a))
}

impl Places {
    fn inner(&self) -> MutexGuard<'_, Inner> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }
    /// Tasks that have a place and do not count as workers yet.
    pub fn coming(&self) -> usize {
        self.inner().coming()
    }
    /// The task that writes in this folder.
    pub fn writer(&self, folder: &str) -> Option<String> {
        self.inner().writer(folder).map(Into::into)
    }
    /// So many tasks wait for a place and come before a bot of this weight.
    pub fn before(&self, weight: u64, now: u64) -> usize {
        self.inner().tasks_before(weight, now).count()
    }
    pub fn bots_wait(&self, bots: Vec<(String, u64)>) {
        self.inner().bots = bots;
    }
}

impl Room for Engine {
    /// Not under the engine's lock.
    fn enter(&self, want: &Want, now: u64) -> Result<(), Full> {
        self.load.look(now, || self.host.load());
        if self.goes_down() || self.rests() {
            let why = "the server is about to be replaced".into();
            return Err(Full::Load { why });
        }
        let bots = self.lock();
        let mut inner = self.places.inner();
        inner.tasks.retain(|(w, _)| w.who != want.who);
        if inner.inside.iter().any(|i| i.want.who == want.who) {
            return Ok(());
        }
        if let Some(folder) = &want.writes {
            let by_bot = || {
                let works = |l: &&crate::engine::Live| {
                    let own = l.bot.spec.whole().is_some_and(|(_, dir)| same(dir, folder));
                    own && !l.runs.is_empty()
                };
                bots.values().find(works).map(|l| &*l.bot.meta.id)
            };
            if let Some(who) = inner.writer(folder).or_else(by_bot) {
                return Err(Full::Folder { who: who.into() });
            }
        }
        if let Some(why) = self.load.over() {
            return Err(Full::Load { why });
        }
        let coming = |l: &crate::engine::Live| {
            let runs = l.runs.values();
            runs.filter(|r| r.who.task.is_some() && r.watch.pid.is_none())
                .count()
        };
        let starting = inner.coming() + bots.values().map(coming).sum::<usize>();
        // Of the same weight, the bot goes first: it never waits for this one.
        let heavier = inner.bots.iter().filter(|(_, w)| *w >= want.weight);
        let before: Vec<String> = heavier
            .map(|(id, _)| &**id)
            .chain(inner.tasks_before(want.weight, now))
            .map(Into::into)
            .collect();
        // The host asks others; the engine's lock keeps every other one out.
        drop(inner);
        let full = match self.host.place(starting) {
            Err(limit) => Full::Workers { limit },
            Ok(()) => match (self.host.place(starting + before.len()), before.first()) {
                (Err(_), Some(who)) => Full::Turn { who: who.clone() },
                _ => {
                    self.places.inner().inside.push(Inside {
                        want: want.clone(),
                        began: false,
                    });
                    return Ok(());
                }
            },
        };
        self.places.inner().tasks.push((want.clone(), now));
        Err(full)
    }

    fn began(&self, want: &Want) {
        let mut inner = self.places.inner();
        inner.inside.retain(|i| i.want.who != want.who);
        inner.inside.push(Inside {
            want: want.clone(),
            began: true,
        });
    }

    fn leave(&self, who: &str) {
        let mut inner = self.places.inner();
        inner.inside.retain(|i| i.want.who != who);
        inner.tasks.retain(|(w, _)| w.who != who);
    }
}

#[cfg(test)]
#[path = "room_tests.rs"]
mod tests;
