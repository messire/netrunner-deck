//! The connections of the agents' hosts (docs/adr/0017-node-sync.md, "Many
//! agents on a server"). On Unix they wait in one place and a few threads
//! take their turns; on Windows each has its thread, which takes the same
//! turns. What a turn is belongs to `api/agent.rs`, whose turn it is to
//! `deck_agent::links`.

use std::io;
use std::sync::atomic::AtomicBool;
use std::sync::Arc;
use std::time::Duration;

use deck_agent::links::{Link, Next};

use crate::ipc::LocalStream;

/// A [`Link`] over a connection.
pub(super) trait Host: Send {
    fn stream(&self) -> &LocalStream;

    /// It writes, too.
    const WRITES: bool;

    /// How often its own thread looks at it, where it has one.
    #[cfg_attr(unix, allow(dead_code))]
    const EVERY: Duration;

    fn turn(&mut self) -> Next;
    fn end(&mut self, panicked: bool);
}

/// The server's `running`, for the turns.
static RUNNING: std::sync::OnceLock<Arc<AtomicBool>> = std::sync::OnceLock::new();

pub(super) fn is_running() -> bool {
    RUNNING
        .get()
        .is_none_or(|r| r.load(std::sync::atomic::Ordering::Relaxed))
}

/// A connection by its number, known before anybody can wake it.
pub(super) struct Reserved {
    number: u64,
    started: bool,
}

impl Drop for Reserved {
    fn drop(&mut self) {
        if !self.started {
            system::forget(self.number);
        }
    }
}

pub(super) fn reserve(number: u64) -> Reserved {
    system::reserve(number);
    Reserved {
        number,
        started: false,
    }
}

/// Something happened that connection `number` has to look at. May be called
/// with the registry held.
pub(super) fn wake(number: u64) {
    system::wake(number);
}

impl Reserved {
    /// Gives the connection its turns until it ends. (On Windows this thread
    /// takes them.)
    pub(super) fn run(mut self, host: impl Host + 'static) -> io::Result<()> {
        self.started = true;
        system::run(self.number, host)
    }
}

/// The server starts: its threads for the hosts, before there are any.
pub(super) fn start(running: &Arc<AtomicBool>) -> io::Result<()> {
    if RUNNING.set(Arc::clone(running)).is_err() {
        return Ok(());
    }
    system::start()
}

#[cfg(unix)]
mod system {
    use std::io;
    use std::os::fd::{AsFd as _, AsRawFd, RawFd};
    use std::sync::{Arc, OnceLock};

    use deck_agent::links::{Links, Poller, Watch};

    use super::{is_running, Host, Link, LocalStream, Next};
    use crate::thread_spawn::spawn_named;

    struct System {
        links: Arc<Links>,
        watch: Watch,
    }

    static SYSTEM: OnceLock<System> = OnceLock::new();

    pub(super) fn start() -> io::Result<()> {
        let (poller, links, watch) = Poller::new()?;
        let workers = std::thread::available_parallelism().map_or(2, |n| n.get().clamp(2, 8));
        for _ in 0..workers {
            let links = Arc::clone(&links);
            spawn_named("deck-hosts", move || links.work())?;
        }
        spawn_named("deck-hosts-wait", move || poller.run(is_running))?;
        let _ = SYSTEM.set(System { links, watch });
        Ok(())
    }

    fn links() -> Option<&'static Links> {
        SYSTEM.get().map(|s| &*s.links)
    }

    pub(super) fn reserve(number: u64) {
        if let Some(links) = links() {
            links.reserve(number);
        }
    }

    pub(super) fn forget(number: u64) {
        if let Some(links) = links() {
            links.forget(number);
        }
    }

    pub(super) fn wake(number: u64) {
        if let Some(links) = links() {
            links.wake(number);
        }
    }

    struct Fd(RawFd);

    impl AsRawFd for Fd {
        fn as_raw_fd(&self) -> RawFd {
            self.0
        }
    }

    fn fd(stream: &LocalStream) -> Fd {
        let LocalStream::UdSocket(socket) = stream;
        Fd(socket.as_fd().as_raw_fd())
    }

    /// One whose socket is watched, until it ends and is closed.
    struct Watched<H>(H);

    impl<H: Host> Link for Watched<H> {
        fn turn(&mut self) -> Next {
            self.0.turn()
        }

        fn end(&mut self, panicked: bool) {
            if let Some(system) = SYSTEM.get() {
                system.watch.remove(&fd(self.0.stream()));
            }
            self.0.end(panicked);
        }
    }

    pub(super) fn run(number: u64, mut host: impl Host + 'static) -> io::Result<()> {
        let watched = SYSTEM
            .get()
            .ok_or_else(|| io::Error::other("the server has not started"))
            .and_then(|s| {
                s.watch.add(&fd(host.stream()), number, watched(&host))?;
                Ok(&s.links)
            });
        match watched {
            Ok(links) => {
                links.start(number, Box::new(Watched(host)));
                Ok(())
            }
            Err(err) => {
                forget(number);
                host.end(false);
                Err(err)
            }
        }
    }

    fn watched<H: Host>(_: &H) -> bool {
        H::WRITES
    }
}

#[cfg(windows)]
mod system {
    use std::collections::HashMap;
    use std::io;
    use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

    use deck_agent::links::{drive, Bell};

    use super::{Host, Link, Next};

    static BELLS: Mutex<Option<HashMap<u64, Arc<Bell>>>> = Mutex::new(None);

    fn bells() -> MutexGuard<'static, Option<HashMap<u64, Arc<Bell>>>> {
        BELLS.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub(super) fn start() -> io::Result<()> {
        Ok(())
    }

    pub(super) fn reserve(number: u64) {
        bells().get_or_insert_default().entry(number).or_default();
    }

    pub(super) fn forget(number: u64) {
        bells().get_or_insert_default().remove(&number);
    }

    pub(super) fn wake(number: u64) {
        if let Some(bell) = bells().as_ref().and_then(|b| b.get(&number)) {
            bell.ring();
        }
    }

    struct Threaded<H>(H);

    impl<H: Host> Link for Threaded<H> {
        fn turn(&mut self) -> Next {
            self.0.turn()
        }

        fn end(&mut self, panicked: bool) {
            self.0.end(panicked);
        }
    }

    pub(super) fn run<H: Host + 'static>(number: u64, host: H) -> io::Result<()> {
        let bell = Arc::clone(bells().get_or_insert_default().entry(number).or_default());
        drive(&mut Threaded(host), &bell, H::EVERY);
        forget(number);
        Ok(())
    }
}
