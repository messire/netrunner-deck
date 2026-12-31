//! How this node is (ADR 0020): what the server knows of its own queues,
//! calls and agents for `deck_health` (here), the thread that measures
//! (`measure`), and the replies to `deck.health.*` (`replies`).
//!
//! * [`server_cells`]: the columns of `wire::SERVER_OWN`; [`roots`]: the hosts
//!   whose trees `deck_health::procs` sums up. One thread asks for them.
//! * [`Client`]: one open stream; it knows what is being written to it. That is
//!   all a stream does for it: two looks at the clock and a lock of its own
//!   for each line. What waits is counted by whoever has it
//!   (`deck_agent::tally`), and a node stream has no queue: it is behind by the
//!   records that are newer than its position.

use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use deck_agent::node::Had;
use deck_agent::tally::{self, Tally};
use deck_health::procs::Root;
use deck_health::wire::{Cell, SERVER_OWN};

use super::{agent, health_calls, node};

mod measure;
mod replies;

pub(crate) use measure::{start, stop};
pub(crate) use replies::handle;

/// A write that takes less is a copy into the socket's buffer: the client did
/// not hold it up.
const STUCK: Duration = Duration::from_millis(1);

/// Time that writes which have ended were stuck, us.
static STUCK_US: AtomicU64 = AtomicU64::new(0);
static CLIENTS: Mutex<Vec<Arc<Mutex<Option<Write>>>>> = Mutex::new(Vec::new());

fn lock<T>(of: &Mutex<T>) -> MutexGuard<'_, T> {
    of.lock().unwrap_or_else(PoisonError::into_inner)
}

/// What is being written to a client now.
#[derive(Debug, Clone, Copy)]
struct Write {
    began: Instant,
    /// Since when what is in it waited.
    since: Instant,
    bytes: usize,
    /// Of a node stream: what the client had before this line.
    had: Option<Had>,
}

/// One client of `deck.agent.node`, `.chat` or `.subscribe`, while it is there.
pub(super) struct Client {
    writing: Arc<Mutex<Option<Write>>>,
}

impl Client {
    pub(super) fn new() -> Client {
        let writing = Arc::default();
        lock(&CLIENTS).push(Arc::clone(&writing));
        Client { writing }
    }

    /// A line of so many bytes is written to it until the guard is dropped.
    /// `had`: of a node stream, before the line.
    pub(super) fn writes(&self, since: Instant, bytes: usize, had: Option<Had>) -> Writes<'_> {
        *lock(&self.writing) = Some(Write {
            began: Instant::now(),
            since,
            bytes,
            had,
        });
        Writes(self)
    }
}

impl Drop for Client {
    fn drop(&mut self) {
        lock(&CLIENTS).retain(|c| !Arc::ptr_eq(c, &self.writing));
    }
}

pub(super) struct Writes<'a>(&'a Client);

impl Drop for Writes<'_> {
    fn drop(&mut self) {
        let took = lock(&self.0.writing).take().map(|w| w.began.elapsed());
        if let Some(took) = took.filter(|t| *t >= STUCK) {
            STUCK_US.fetch_add(took.as_micros() as u64, Relaxed);
        }
    }
}

/// What the clients are behind, now.
#[derive(Debug, Default, Clone, Copy, PartialEq)]
struct Behind {
    events: usize,
    bytes: usize,
    oldest: Duration,
    /// Of the writes that go on.
    stuck: Duration,
}

/// `newer`: how many records are newer than a position.
fn behind(writes: &[Write], now: Instant, newer: impl Fn(u64) -> usize) -> Behind {
    let mut all = Behind::default();
    for write in writes {
        // (Its line has some of the records; of the others no text was made
        // yet, so they have no bytes.)
        all.events += write.had.map_or(1, |had| had.left + newer(had.pos));
        all.bytes += write.bytes;
        all.oldest = all.oldest.max(now.saturating_duration_since(write.since));
        let took = now.saturating_duration_since(write.began);
        if took >= STUCK {
            all.stuck += took;
        }
    }
    all
}

/// Counters that only grow, as they were at the last row.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
struct Counted {
    tally: Tally,
    stuck_ms: u64,
}

/// Since `before`: in, out, merged, lost, time stuck.
fn since(before: Option<Counted>, now: Counted) -> [Cell; 5] {
    let of = |c: Counted| {
        let t = c.tally;
        [t.came, t.went, t.merged, t.lost, c.stuck_ms]
    };
    let Some(before) = before.map(of) else {
        return [None; 5];
    };
    let now = of(now);
    std::array::from_fn(|i| i64::try_from(now[i].checked_sub(before[i])?).ok())
}

fn cell(n: usize) -> Cell {
    i64::try_from(n).ok()
}

/// `calls_open`, `calls_oldest_ms`, `conns`.
fn call_cells() -> [Cell; 3] {
    let open = health_calls::open_calls();
    let oldest = i64::try_from(open.oldest_ms).ok();
    [cell(open.n), oldest, cell(health_calls::conns())]
}

/// The server's own columns, in the order of [`SERVER_OWN`]. For the thread
/// that measures: what is told "since the last row" is since its last call.
/// Holds the lock of the agents and that of the node's records for a moment each,
/// one after the other.
fn server_cells() -> Vec<Cell> {
    static LAST: Mutex<Option<Counted>> = Mutex::new(None);
    let writes: Vec<Write> = {
        let clients = lock(&CLIENTS);
        clients.iter().filter_map(|c| *lock(c)).collect()
    };
    let hub = node::hub();
    let late = behind(&writes, Instant::now(), |pos| hub.newer(pos));
    let stuck_us = STUCK_US.load(Relaxed) + late.stuck.as_micros() as u64;
    let mut tally = tally::all();
    tally.came += hub.came();
    let [q_in, q_out, q_merged, q_lost, stuck] = {
        let mut last = lock(&LAST);
        let mut now = Counted {
            tally,
            stuck_ms: stuck_us / 1000,
        };
        // (A write that ends right now may be missing for a moment.)
        now.stuck_ms = now.stuck_ms.max(last.map_or(0, |l| l.stuck_ms));
        since(last.replace(now), now)
    };
    let [calls_open, calls_oldest, conns] = call_cells();
    let agents = agent::health::agents();
    let cells = vec![
        cell(agent::queued_lines() + late.events),
        cell(agent::queued_bytes() + late.bytes),
        i64::try_from(late.oldest.as_millis()).ok(),
        q_in,
        q_out,
        q_merged,
        q_lost,
        stuck,
        calls_open,
        calls_oldest,
        cell(health_calls::streams()),
        conns,
        cell(agents.active),
        cell(agents.waiting),
        cell(agents.stalled),
    ];
    debug_assert_eq!(cells.len(), SERVER_OWN.len());
    cells
}

/// A host's epoch is `<its pid>-<unix ms>` (`deck_server/agent_host.rs`).
fn root(epoch: &str, pane: String, session: Option<String>) -> Option<Root> {
    let (pid, at) = epoch.split_once('-')?;
    Some(Root {
        pid: pid.parse().ok().filter(|pid| *pid != 0)?,
        epoch_ms: at.parse().ok()?,
        pane,
        session,
    })
}

/// The hosts of the headless panes; whether a pid is still that host is
/// for `deck_health::procs` to see.
fn roots() -> Vec<Root> {
    let hosts = agent::health::hosts().into_iter();
    hosts
        .filter_map(|(epoch, pane, session)| root(&epoch, pane, session))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const S: Duration = Duration::from_secs(1);

    fn at(cells: &[Cell], name: &str) -> Cell {
        cells[SERVER_OWN.iter().position(|n| *n == name).unwrap()]
    }

    #[test]
    fn a_client_that_takes_nothing_is_behind_by_what_it_has_not_got() {
        let began = Instant::now();
        let line = |ago: Duration, had| Write {
            began,
            since: began.checked_sub(ago).unwrap_or(began),
            bytes: 100,
            had,
        };
        let had = Had { pos: 7, left: 3 };
        let writes = [line(Duration::ZERO, None), line(Duration::ZERO, Some(had))];
        let newer = |pos| if pos == 7 { 20 } else { 0 };
        let all = behind(&writes, began + S * 4, newer);
        assert_eq!((all.events, all.bytes), (24, 200));
        assert_eq!((all.oldest, all.stuck), (S * 4, S * 8));
        // One that is only being copied holds nobody up.
        let all = behind(&writes, began + STUCK / 2, newer);
        assert_eq!(all.stuck, Duration::ZERO);
        assert_eq!(behind(&[], began, newer), Behind::default());
    }

    #[test]
    fn counters_are_told_since_the_last_row_and_the_first_one_has_none() {
        let tally = |came, went| Tally {
            came,
            went,
            merged: 1,
            lost: 0,
        };
        let (a, b) = (
            Counted {
                tally: tally(5, 4),
                stuck_ms: 10,
            },
            Counted {
                tally: tally(9, 6),
                stuck_ms: 1010,
            },
        );
        assert_eq!(since(None, a), [None; 5]);
        assert_eq!(
            since(Some(a), b),
            [Some(4), Some(2), Some(0), Some(0), Some(1000)]
        );
    }

    #[test]
    fn a_stuck_write_is_told_while_it_is_and_after() {
        let first = server_cells();
        assert_eq!(first.len(), SERVER_OWN.len());
        let ping = r#"{"id":"1","method":"ping","params":{}}"#;
        health_calls::connection(Instant::now(), || {
            let _call = health_calls::handled(ping);
            std::thread::sleep(Duration::from_millis(20));
            let now = server_cells();
            assert!(at(&now, "calls_open") >= Some(1) && at(&now, "conns") >= Some(1));
            assert!(at(&now, "calls_oldest_ms") >= Some(20), "{now:?}");
        });
        let stream = health_calls::handled(r#"{"method":"deck.agent.node"}"#);
        assert!(at(&server_cells(), "streams") >= Some(1));
        drop(stream);
        let client = Client::new();
        let writes = client.writes(Instant::now(), 5000, None);
        std::thread::sleep(Duration::from_millis(30));
        let now = server_cells();
        assert!(at(&now, "q_events") >= Some(1) && at(&now, "q_bytes") >= Some(5000));
        assert!(at(&now, "q_oldest_ms") >= Some(30));
        assert!(at(&now, "write_blocked_ms") >= Some(29), "{now:?}");
        std::thread::sleep(Duration::from_millis(30));
        drop(writes);
        let now = server_cells();
        assert!(at(&now, "write_blocked_ms") >= Some(29), "{now:?}");
        drop(client);
    }

    #[test]
    fn a_host_is_found_by_its_epoch() {
        let of = |epoch: &str| root(epoch, "p-1".into(), None);
        let found = of("4711-1700000000000").unwrap();
        assert_eq!((found.pid, found.epoch_ms), (4711, 1_700_000_000_000));
        for odd in ["", "4711", "x-1", "0-1", "-1", "99999999999-1", "1-1-1"] {
            assert_eq!(of(odd), None, "{odd}");
        }
    }
}
