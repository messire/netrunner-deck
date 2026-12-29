//! Whether the system has room for another thread.
//!
//! A thread takes four memory maps on Linux (its stack and its signal stack,
//! each with a guard page), and a process may have `vm.max_map_count` of
//! them. The last two are made by the thread itself: when they are refused,
//! Rust's standard library ends the whole process, and nothing can catch
//! that. So it is counted before. (Counted, not tried: who takes maps to see
//! whether they are there takes them from a thread that just begins.)

use std::io;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

/// Left for what does not ask here: the async runtime, libraries, memory.
const MARGIN: usize = 2048;
/// Reckoned for a thread; what it does takes some too.
const PER_THREAD: usize = 8;
/// What one that was let go and has not begun will still take.
const PER_START: usize = 4;
/// How long a count holds, and how long a "no".
const COUNTED: Duration = Duration::from_secs(1);
const REFUSED: Duration = Duration::from_millis(100);

/// Memory maps this process may still take; `None`: there is no such limit
/// here. (An error: it could not be read.)
pub fn free_maps() -> io::Result<Option<usize>> {
    #[cfg(target_os = "linux")]
    {
        use std::io::Read as _;
        let limit = std::fs::read_to_string("/proc/sys/vm/max_map_count")?;
        let limit: usize = (limit.trim().parse()).map_err(|_| io::ErrorKind::InvalidData)?;
        let mut maps = std::fs::File::open("/proc/self/maps")?;
        let (mut used, mut buf) = (0, [0; 16 * 1024]);
        loop {
            match maps.read(&mut buf) {
                Ok(0) => return Ok(Some(limit.saturating_sub(used))),
                Ok(n) => used += buf[..n].iter().filter(|b| **b == b'\n').count(),
                Err(err) if err.kind() == io::ErrorKind::Interrupted => {}
                Err(err) => return Err(err),
            }
        }
    }
    #[cfg(not(target_os = "linux"))]
    Ok(None)
}

#[derive(Default)]
struct State {
    /// Threads that may start before it is counted again.
    left: usize,
    counted: Option<Instant>,
    refused: Option<Instant>,
    /// Let go, and not begun.
    starting: usize,
}

/// One for the process.
pub struct Room {
    state: Arc<Mutex<State>>,
    free: Box<dyn Fn() -> Option<usize> + Send + Sync>,
}

/// Leave to start one thread. The thread says [`Leave::begun`] first thing;
/// one that is dropped before gives its place back.
pub struct Leave {
    state: Arc<Mutex<State>>,
    begun: bool,
}

impl Room {
    /// `free`: the maps that are left, `None` when there is no limit or it is
    /// not known.
    pub fn new(free: impl Fn() -> Option<usize> + Send + Sync + 'static) -> Room {
        Room {
            state: Arc::default(),
            free: Box::new(free),
        }
    }

    pub fn leave(&self) -> io::Result<Leave> {
        self.leave_at(Instant::now())
    }

    fn leave_at(&self, now: Instant) -> io::Result<Leave> {
        let within = |at: Option<Instant>, time| {
            at.is_some_and(|at: Instant| now.saturating_duration_since(at) < time)
        };
        let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        if within(state.refused, REFUSED) {
            return Err(no_room());
        }
        if state.left == 0 || !within(state.counted, COUNTED) {
            let taken = MARGIN + state.starting * PER_START;
            state.left = match (self.free)() {
                Some(free) => free.saturating_sub(taken) / 2 / PER_THREAD,
                None => usize::MAX,
            };
            state.counted = Some(now);
            state.refused = (state.left == 0).then_some(now);
            if state.left == 0 {
                return Err(no_room());
            }
        }
        state.left -= 1;
        state.starting += 1;
        Ok(Leave {
            state: Arc::clone(&self.state),
            begun: false,
        })
    }
}

fn no_room() -> io::Error {
    io::Error::new(
        io::ErrorKind::WouldBlock,
        "no room for another thread: the memory maps of this process are used up (vm.max_map_count)",
    )
}

impl Leave {
    /// The thread runs: it has its maps.
    pub fn begun(mut self) {
        self.begun = true;
    }
}

impl Drop for Leave {
    fn drop(&mut self) {
        let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        state.starting -= 1;
        if !self.begun {
            state.left = state.left.saturating_add(1);
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering::SeqCst};

    use super::*;

    fn room(free: usize) -> (Room, Arc<AtomicUsize>, Arc<AtomicUsize>) {
        let (free, looks) = (Arc::new(AtomicUsize::new(free)), Arc::default());
        let (f, l) = (Arc::clone(&free), Arc::<AtomicUsize>::clone(&looks));
        let room = Room::new(move || {
            l.fetch_add(1, SeqCst);
            Some(f.load(SeqCst))
        });
        (room, free, looks)
    }

    #[test]
    fn the_margin_is_left_alone() {
        let (room, free, _) = room(MARGIN + 2 * PER_THREAD - 1);
        let now = Instant::now();
        assert!(room.leave_at(now).is_err());
        // A "no" holds for a moment, then it is counted again.
        free.store(MARGIN + 2 * PER_THREAD, SeqCst);
        assert!(room.leave_at(now + REFUSED / 2).is_err());
        assert!(room.leave_at(now + REFUSED).is_ok());
    }

    #[test]
    fn it_is_counted_again_when_the_budget_is_spent_or_old() {
        let (room, free, looks) = room(MARGIN + 2 * PER_THREAD * 10);
        let now = Instant::now();
        for _ in 0..10 {
            room.leave_at(now).unwrap().begun();
        }
        assert_eq!(looks.load(SeqCst), 1);
        free.store(MARGIN, SeqCst);
        assert!(room.leave_at(now).is_err());
        assert_eq!(looks.load(SeqCst), 2);
        // Much was free once: that says nothing about later.
        free.store(MARGIN + 100_000, SeqCst);
        room.leave_at(now + COUNTED).unwrap().begun();
        free.store(0, SeqCst);
        assert!(room.leave_at(now + COUNTED * 2).is_err());
    }

    #[test]
    fn those_that_have_not_begun_are_reckoned_and_a_failed_one_gives_back() {
        let (room, _, _) = room(MARGIN + 2 * PER_THREAD * 2);
        let now = Instant::now();
        let (a, b) = (room.leave_at(now).unwrap(), room.leave_at(now).unwrap());
        // Spent, and what the two will take is not free.
        assert_eq!(room.state.lock().unwrap().starting, 2);
        assert!(room.leave_at(now).is_ok_and(|_| true), "one is left of it");
        a.begun();
        let left = room.state.lock().unwrap().left;
        drop(b);
        let state = room.state.lock().unwrap();
        assert_eq!((state.starting, state.left), (0, left + 1));
    }

    #[test]
    fn without_a_limit_there_is_always_room() {
        let room = Room::new(|| None);
        let all: Vec<_> = (0..1000).map(|_| room.leave().unwrap()).collect();
        drop(all);
        assert_eq!(room.state.lock().unwrap().starting, 0);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn threads_are_seen_in_the_count() {
        let before = free_maps().unwrap().unwrap();
        let (tx, rx) = std::sync::mpsc::channel::<()>();
        let rx = Arc::new(Mutex::new(rx));
        let threads: Vec<_> = (0..64)
            .map(|_| {
                let rx = Arc::clone(&rx);
                std::thread::spawn(move || {
                    let _ = rx.lock().unwrap().recv();
                })
            })
            .collect();
        std::thread::sleep(Duration::from_millis(200));
        let after = free_maps().unwrap().unwrap();
        assert!(before - after >= 64 * 2, "{before} {after}");
        drop(tx);
        threads.into_iter().for_each(|t| t.join().unwrap());
    }
}
