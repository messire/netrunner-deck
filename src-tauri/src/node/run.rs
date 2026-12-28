//! The connection of a node: one `deck.agent.node` stream, opened again when
//! it breaks; on a server that does not have it, `older.rs`.

use std::hash::{BuildHasher, Hasher, RandomState};
use std::sync::{Arc, Condvar, Mutex, PoisonError};
use std::time::{Duration, Instant};

use serde_json::Value;

use super::copy::{now_ms, remove_files, Copy};
use super::fold::{text, Fold, Unfit};
use super::{lock, not_here, Disk, Node, Way};
use crate::bridge::Cancel;

const PAUSE: Duration = Duration::from_millis(500);
const LONGEST_PAUSE: Duration = Duration::from_secs(30);

/// Before try number `tries` + 1: as the lanes wait, anything up to a time
/// that doubles, so that many streams do not come back in step.
pub(super) fn backoff(tries: u32) -> Duration {
    let most = PAUSE.saturating_mul(1 << tries.min(10)).min(LONGEST_PAUSE);
    let random = RandomState::new().build_hasher().finish();
    most.mul_f64(random as f64 / u64::MAX as f64)
}

/// Cancels a stream that says nothing for too long. The time in which a line
/// is dealt with does not count.
pub(super) struct Watchdog(Arc<Watched>);

struct Watched {
    state: Mutex<Watch>,
    changed: Condvar,
}

struct Watch {
    last: Instant,
    busy: bool,
    over: bool,
    fired: bool,
    heard: bool,
}

impl Watchdog {
    pub(super) fn new(cancel: Cancel, silence: Duration) -> Watchdog {
        let watched = Arc::new(Watched {
            state: Mutex::new(Watch {
                last: Instant::now(),
                busy: false,
                over: false,
                fired: false,
                heard: false,
            }),
            changed: Condvar::new(),
        });
        let own = watched.clone();
        std::thread::spawn(move || {
            let mut state = lock(&own.state);
            while !state.over {
                let left = silence.saturating_sub(state.last.elapsed());
                if left.is_zero() && !state.busy {
                    state.fired = true;
                    drop(state);
                    cancel.cancel();
                    return;
                }
                let left = if state.busy { silence } else { left };
                state = own
                    .changed
                    .wait_timeout(state, left)
                    .unwrap_or_else(PoisonError::into_inner)
                    .0;
            }
        });
        Watchdog(watched)
    }

    /// A line came; `work` is what is done with it.
    pub(super) fn line<T>(&self, work: impl FnOnce() -> T) -> T {
        lock(&self.0.state).busy = true;
        let out = work();
        let mut state = lock(&self.0.state);
        state.busy = false;
        state.heard = true;
        state.last = Instant::now();
        out
    }

    /// Whether it said anything at all.
    pub(super) fn heard(&self) -> bool {
        lock(&self.0.state).heard
    }

    pub(super) fn fired(&self) -> bool {
        lock(&self.0.state).fired
    }
}

impl Drop for Watchdog {
    fn drop(&mut self) {
        lock(&self.0.state).over = true;
        self.0.changed.notify_all();
    }
}

/// How a connection ended.
enum End {
    /// What Deck had did not fit and is gone: at once again, without it.
    Again,
    Not(Way),
    Broken {
        error: String,
        was_live: bool,
    },
}

impl Node {
    pub(super) fn run(&self) {
        self.take_folder();
        self.read_told();
        self.ring();
        let mut tries = 0;
        while let Some(cancel) = self.leash.next() {
            // (The Deck that had it may be gone by now.)
            self.take_folder();
            match self.listen(&cancel) {
                End::Again => {}
                End::Not(way) => {
                    tries = 0;
                    self.settle_without(way);
                    if way == Way::Older {
                        self.follow_older();
                    } else {
                        while !self.pause(Duration::from_secs(3600)) {}
                    }
                }
                End::Broken { error, was_live } => {
                    if was_live {
                        tries = 0;
                    }
                    self.broken(error);
                    self.pause(backoff(tries));
                    tries += 1;
                }
            }
        }
    }

    /// The server speaks, but has no node stream.
    fn settle_without(&self, way: Way) {
        {
            let mut state = lock(&self.state);
            state.way = way;
            state.error = None;
            state.epoch = None;
            state.notes_ops = false;
            state.unhide(|_| true);
        }
        self.settle(Some(way));
        self.ring();
    }

    fn broken(&self, error: String) {
        tracing::info!(server = %self.server, %error, "the stream of a node ended");
        {
            let mut state = lock(&self.state);
            state.fold.unlink();
            state.way = Way::Unknown;
            state.error = Some(error);
        }
        self.settle(None);
        self.ring();
    }

    fn listen(&self, cancel: &Cancel) -> End {
        let (params, had_nothing) = {
            let state = lock(&self.state);
            (state.fold.params(), state.fold.is_empty())
        };
        let dog = Watchdog::new(cancel.clone(), self.pace.silence);
        let mut unfit = None;
        let result = self
            .wire
            .stream("deck.agent.node", params, cancel, &mut |line| {
                dog.line(|| match self.take(&line) {
                    Ok(()) => !cancel.is_cancelled(),
                    Err(why) => {
                        unfit = Some(why.0);
                        false
                    }
                })
            });
        let was_live = lock(&self.state).fold.live();
        let error = match (unfit, result) {
            (Some(why), _) if !had_nothing => {
                tracing::info!(server = %self.server, why, "the copy of a node is taken anew");
                return End::Again;
            }
            (Some(why), _) => why.to_string(),
            _ if dog.fired() => "the server says nothing".to_string(),
            (_, Ok(())) => "the stream ended".to_string(),
            (_, Err(err)) => match not_here(&err) {
                Some(way) => return End::Not(way),
                None => err.to_string(),
            },
        };
        End::Broken { error, was_live }
    }

    /// One line: kept first, then shown.
    fn take(&self, line: &Value) -> Result<(), Unfit> {
        let head = line.get("result");
        let live = text(line, "event") == Some("deck.node.live");
        let known = head.is_some() || live || text(line, "event") == Some("deck.node.batch");
        let mut disk = lock(&self.disk);
        if self.leash.ended() {
            return Ok(());
        }
        if known {
            self.keep(&mut disk, |copy| copy.line(line));
        }
        let unsaved;
        {
            let mut state = lock(&self.state);
            if let Err(unfit) = state.fold.line(line) {
                state.fold = Fold::default();
                state.look_at_all = true;
                state.inputs.clear();
                state.answered.clear();
                drop(state);
                self.renew_copy(&mut disk);
                return Err(unfit);
            }
            if let Some(head) = head {
                state.head(head);
            }
            if live {
                state.settle_told();
            }
            if state.fold.live() {
                state.as_of = Some(now_ms());
            }
            state.sweep();
            unsaved = state.unsaved;
        }
        if disk.copy.as_ref().is_some_and(Copy::is_long) {
            let (fold, dirs) = {
                let state = lock(&self.state);
                (state.fold.clone(), state.dirs.clone())
            };
            if fold.settled() {
                self.keep(&mut disk, |copy| copy.compact(&fold, &dirs));
            }
        }
        drop(disk);
        if head.is_some() {
            self.settle(Some(Way::Node));
        }
        if known {
            self.ring();
        }
        if live && unsaved {
            self.ring_told();
        }
        Ok(())
    }

    fn renew_copy(&self, disk: &mut Disk) {
        if disk.lock.is_none() {
            return;
        }
        let was_open = disk.copy.take().is_some();
        // (Also what one that is to be tried again has left.)
        remove_files(&self.dir);
        if was_open {
            match Copy::open(&self.dir, &self.address) {
                Ok((copy, _)) => disk.copy = Some(copy),
                Err(err) => disk.failed(&err, self.pace.retry),
            }
        }
    }
}
