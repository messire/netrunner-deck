//! Connections that cost no thread while nothing happens on them
//! (docs/adr/0017-node-sync.md, "Many agents on a server").
//!
//! A connection is a [`Link`]: a `turn` does all there is to do now and says
//! when to look again. [`Links`] gives turns to a few workers, whenever a
//! connection was woken or its time has come. One worker at a time has a
//! connection, and a wake during a turn means one more turn, so what happens
//! on a connection keeps its order and nothing is missed. A turn never waits
//! for the other side.
//!
//! On Unix [`Poller`] wakes them by their sockets. A Windows pipe can be
//! neither waited on without reading nor written without blocking: there each
//! connection keeps its thread, which takes the same turns ([`drive`]).

use std::collections::{BTreeSet, HashMap, VecDeque};
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

/// What a connection wants after a turn.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Next {
    /// A turn when it is woken, or then at the latest.
    Park(Option<Instant>),
    /// Another turn, after those of the others.
    Again,
    End,
}

pub trait Link: Send {
    fn turn(&mut self) -> Next;

    /// The connection ended, by its own word, with the server, or as a turn
    /// panicked. Called once.
    fn end(&mut self, panicked: bool);
}

/// The next turn; a panic ends the connection and nothing else.
fn turn_of(link: &mut dyn Link) -> (Next, bool) {
    match catch_unwind(AssertUnwindSafe(|| link.turn())) {
        Ok(next) => (next, false),
        Err(_) => (Next::End, true),
    }
}

fn end_of(link: &mut dyn Link, panicked: bool) {
    let _ = catch_unwind(AssertUnwindSafe(|| link.end(panicked)));
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Phase {
    /// Known by its number, and not started yet.
    Reserved,
    Parked,
    Queued,
    Running,
}

struct Entry {
    phase: Phase,
    /// `None` while a worker has it.
    link: Option<Box<dyn Link>>,
    /// Woken since its turn began (or before it was started).
    woken: bool,
    until: Option<Instant>,
}

#[derive(Default)]
struct State {
    entries: HashMap<u64, Entry>,
    queue: VecDeque<u64>,
    deadlines: BTreeSet<(Instant, u64)>,
    /// The server stops: every connection ends with its next turn.
    stopping: bool,
}

impl State {
    fn queue(&mut self, number: u64) {
        let Some(entry) = self.entries.get_mut(&number) else {
            return;
        };
        if let Some(until) = entry.until.take() {
            self.deadlines.remove(&(until, number));
        }
        entry.phase = Phase::Queued;
        self.queue.push_back(number);
    }
}

/// The connections by number, and whose turn it is. Its lock is the last
/// one: nothing else is locked, or called, while it is held.
pub struct Links {
    state: Mutex<State>,
    work: Condvar,
    /// Tells whoever waits for the deadlines that there is an earlier one.
    earlier: Box<dyn Fn() + Send + Sync>,
}

impl Links {
    pub fn new(earlier: impl Fn() + Send + Sync + 'static) -> Links {
        Links {
            state: Mutex::default(),
            work: Condvar::new(),
            earlier: Box::new(earlier),
        }
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Makes `number` known, before anybody can wake it. It is never used for
    /// another connection.
    pub fn reserve(&self, number: u64) {
        let entry = Entry {
            phase: Phase::Reserved,
            link: None,
            woken: false,
            until: None,
        };
        self.state().entries.insert(number, entry);
    }

    /// It does not come to a connection.
    pub fn forget(&self, number: u64) {
        self.state().entries.remove(&number);
    }

    /// Gives the reserved number its connection, and that its first turn.
    pub fn start(&self, number: u64, link: Box<dyn Link>) {
        let mut state = self.state();
        let entry = state.entries.entry(number).or_insert(Entry {
            phase: Phase::Reserved,
            link: None,
            woken: false,
            until: None,
        });
        entry.link = Some(link);
        entry.woken = false;
        state.queue(number);
        drop(state);
        self.work.notify_one();
    }

    /// Something happened that the connection has to look at.
    pub fn wake(&self, number: u64) {
        let mut state = self.state();
        let Some(entry) = state.entries.get_mut(&number) else {
            return;
        };
        match entry.phase {
            Phase::Queued => {}
            Phase::Reserved | Phase::Running => entry.woken = true,
            Phase::Parked => {
                state.queue(number);
                drop(state);
                self.work.notify_one();
            }
        }
    }

    /// Gives a turn to everyone whose time has come, and says when the next
    /// one's does.
    pub fn due(&self, now: Instant) -> Option<Instant> {
        let mut state = self.state();
        let mut any = false;
        while let Some(&(until, number)) = state.deadlines.first() {
            if until > now {
                break;
            }
            state.queue(number);
            any = true;
        }
        let next = state.deadlines.first().map(|(until, _)| *until);
        drop(state);
        if any {
            self.work.notify_all();
        }
        next
    }

    /// The server stops: ends all, and whoever comes after.
    pub fn stop(&self) {
        let mut state = self.state();
        if state.stopping {
            return;
        }
        state.stopping = true;
        let parked = |e: &Entry| e.phase == Phase::Parked;
        let all: Vec<u64> = (state.entries.iter())
            .filter(|(_, e)| parked(e))
            .map(|(n, _)| *n)
            .collect();
        for number in all {
            state.queue(number);
        }
        drop(state);
        self.work.notify_all();
    }

    pub fn len(&self) -> usize {
        self.state().entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// One worker: takes turns for ever.
    pub fn work(&self) {
        loop {
            self.one(true);
        }
    }

    /// Takes one turn; `false`: there was none, and it did not `wait`.
    fn one(&self, wait: bool) -> bool {
        let (number, mut link, stopping) = {
            let mut state = self.state();
            loop {
                if let Some(number) = state.queue.pop_front() {
                    let stopping = state.stopping;
                    let Some(entry) = state.entries.get_mut(&number) else {
                        continue;
                    };
                    let Some(link) = entry.link.take() else {
                        continue;
                    };
                    entry.phase = Phase::Running;
                    entry.woken = false;
                    break (number, link, stopping);
                }
                if !wait {
                    return false;
                }
                state = self
                    .work
                    .wait(state)
                    .unwrap_or_else(PoisonError::into_inner);
            }
        };
        let (next, panicked) = if stopping {
            (Next::End, false)
        } else {
            turn_of(&mut *link)
        };
        if next == Next::End {
            self.forget(number);
            end_of(&mut *link, panicked);
            return true;
        }
        let mut state = self.state();
        let stopping = state.stopping;
        let Some(entry) = state.entries.get_mut(&number) else {
            return true;
        };
        entry.link = Some(link);
        match next {
            Next::Park(until) if !entry.woken && !stopping => {
                entry.phase = Phase::Parked;
                entry.until = until;
                let Some(until) = until else {
                    return true;
                };
                state.deadlines.insert((until, number));
                let first = state.deadlines.first() == Some(&(until, number));
                drop(state);
                if first {
                    (self.earlier)();
                }
            }
            _ => {
                state.queue(number);
                drop(state);
                self.work.notify_one();
            }
        }
        true
    }
}

/// Whether a server still runs. There may be two for a moment: an update that
/// fails late starts another one in the same process and ends the first, and
/// the connections stay.
#[derive(Default)]
pub struct Running(Mutex<Vec<Arc<AtomicBool>>>);

impl Running {
    pub const fn new() -> Running {
        Running(Mutex::new(Vec::new()))
    }

    /// A server starts, and says with `flag` how long it runs; `true` for the
    /// first one.
    pub fn add(&self, flag: &Arc<AtomicBool>) -> bool {
        let mut flags = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        let first = flags.is_empty();
        // (The last one stays, also when it has ended: this is not the first.)
        flags.push(Arc::clone(flag));
        first
    }

    pub fn any(&self) -> bool {
        let flags = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        flags.iter().any(|f| f.load(Ordering::Relaxed))
    }
}

/// At most so many at once; whoever comes then waits.
pub struct Places {
    taken: Mutex<usize>,
    freed: Condvar,
    max: usize,
}

/// One of them, until it is dropped.
pub struct Place(Arc<Places>);

impl Places {
    pub fn new(max: usize) -> Arc<Places> {
        Arc::new(Places {
            taken: Mutex::default(),
            freed: Condvar::new(),
            max,
        })
    }

    /// Waits for a place as long as it is `going`, asked every `look`.
    pub fn take(self: &Arc<Self>, look: Duration, going: impl Fn() -> bool) -> Option<Place> {
        let mut taken = self.taken.lock().unwrap_or_else(PoisonError::into_inner);
        while *taken >= self.max {
            if !going() {
                return None;
            }
            let wait = self.freed.wait_timeout(taken, look);
            taken = wait.unwrap_or_else(PoisonError::into_inner).0;
        }
        *taken += 1;
        Some(Place(Arc::clone(self)))
    }
}

impl Drop for Place {
    fn drop(&mut self) {
        let mut taken = self.0.taken.lock().unwrap_or_else(PoisonError::into_inner);
        *taken -= 1;
        self.0.freed.notify_one();
    }
}

/// Wakes one thread that takes the turns of one connection. A ring while
/// nobody waits is kept.
#[derive(Default)]
pub struct Bell {
    rung: Mutex<bool>,
    wake: Condvar,
}

impl Bell {
    pub fn ring(&self) {
        *self.rung.lock().unwrap_or_else(PoisonError::into_inner) = true;
        self.wake.notify_one();
    }

    /// Until it was rung, `timeout` at most.
    pub fn wait(&self, timeout: Duration) {
        let rung = self.rung.lock().unwrap_or_else(PoisonError::into_inner);
        let (mut rung, _) = self
            .wake
            .wait_timeout_while(rung, timeout, |rung| !*rung)
            .unwrap_or_else(PoisonError::into_inner);
        *rung = false;
    }
}

/// All turns of one connection on this thread, until it ends. `every`: how
/// often it looks at its pipe, of which nobody tells it.
pub fn drive(link: &mut dyn Link, bell: &Bell, every: Duration) {
    loop {
        match turn_of(link) {
            (Next::End, panicked) => return end_of(link, panicked),
            (Next::Again, _) => {}
            (Next::Park(until), _) => {
                let left = until.map(|u| u.saturating_duration_since(Instant::now()));
                bell.wait(left.map_or(every, |left| left.min(every)));
            }
        }
    }
}

/// Wakes the connections whose sockets have something for them.
#[cfg(unix)]
pub struct Poller {
    poll: mio::Poll,
    links: Arc<Links>,
}

/// Where a socket is watched.
#[cfg(unix)]
pub struct Watch(mio::Registry);

#[cfg(unix)]
const POKE: mio::Token = mio::Token(usize::MAX);

#[cfg(unix)]
impl Poller {
    /// The poller, its connections, and where their sockets are named.
    pub fn new() -> std::io::Result<(Poller, Arc<Links>, Watch)> {
        let poll = mio::Poll::new()?;
        let watch = Watch(poll.registry().try_clone()?);
        let waker = mio::Waker::new(poll.registry(), POKE)?;
        let links = Arc::new(Links::new(move || {
            let _ = waker.wake();
        }));
        let poller = Poller {
            poll,
            links: Arc::clone(&links),
        };
        Ok((poller, links, watch))
    }

    /// Waits for the sockets and the deadlines as long as `running` says so
    /// (asked every second), then ends every connection.
    pub fn run(mut self, running: impl Fn() -> bool) {
        const LOOK: Duration = Duration::from_secs(1);
        let mut events = mio::Events::with_capacity(1024);
        while running() {
            let next = self.links.due(Instant::now());
            let left = next.map(|n| n.saturating_duration_since(Instant::now()));
            // (Rounded up: a wait of 0 ms would only turn in a circle.)
            let left = left.map_or(LOOK, |l| (l + Duration::from_millis(1)).min(LOOK));
            match self.poll.poll(&mut events, Some(left)) {
                Ok(()) => {
                    for event in &events {
                        if event.token() != POKE {
                            self.links.wake(event.token().0 as u64);
                        }
                    }
                }
                Err(err) if err.kind() == std::io::ErrorKind::Interrupted => {}
                Err(_) => std::thread::sleep(Duration::from_millis(50)),
            }
        }
        self.links.stop();
    }
}

#[cfg(unix)]
impl Watch {
    /// From now on `number` is woken when there is something to read or the
    /// other side went, and with `writes` also when it can write again. Each
    /// is said once: a turn reads and writes until the socket has no more.
    pub fn add(
        &self,
        fd: &impl std::os::fd::AsRawFd,
        number: u64,
        writes: bool,
    ) -> std::io::Result<()> {
        let mut interest = mio::Interest::READABLE;
        if writes {
            interest |= mio::Interest::WRITABLE;
        }
        self.0.register(
            &mut mio::unix::SourceFd(&fd.as_raw_fd()),
            mio::Token(number as usize),
            interest,
        )
    }

    /// Before the socket is closed.
    pub fn remove(&self, fd: &impl std::os::fd::AsRawFd) {
        let _ = self.0.deregister(&mut mio::unix::SourceFd(&fd.as_raw_fd()));
    }
}

#[cfg(test)]
mod tests;
