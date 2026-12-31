//! What measures on both ends (ADR 0020): a [`Machine`] is looked at, a
//! [`Series`] keeps what came of it and watches it, a [`Writer`] has the disk.
//! Whoever uses it has the thread and the loop:
//!
//! 1. `machine.look(roots, detail)` when [`Pace`] says so;
//! 2. `series.put(…)` under the series' lock: no disk, no system call;
//! 3. `series.write_by(&writer, …)`: the batch is written elsewhere.

use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{sync_channel, SyncSender, TrySendError};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use crate::collect::{Collector, Space, Taken};
use crate::history::{self, Batch, History};
use crate::procs::{Procs, Root};
use crate::rules::{self, Watch};
use crate::wire::{Calls, Cell, Row, Top, DETAIL_MS};

/// UTC, ms.
pub fn utc_ms() -> u64 {
    let now = SystemTime::now().duration_since(UNIX_EPOCH);
    now.map_or(0, |t| t.as_millis() as u64)
}

/// Monotonic ms since this process first asked.
pub fn mono_ms() -> u64 {
    static START: OnceLock<Instant> = OnceLock::new();
    START.get_or_init(Instant::now).elapsed().as_millis() as u64
}

pub fn lock<T>(of: &Mutex<T>) -> MutexGuard<'_, T> {
    of.lock().unwrap_or_else(PoisonError::into_inner)
}

// ---- how often -------------------------------------------------------------------

/// Until when it is measured in detail. Asked for by a person, ends by itself.
#[derive(Debug, Default)]
pub struct Detail(AtomicU64);

impl Detail {
    /// For [`DETAIL_MS`] from now on, or no longer.
    pub fn set(&self, on: bool) -> Option<u64> {
        let until = if on { mono_ms() + DETAIL_MS } else { 0 };
        self.0.store(until, Ordering::Relaxed);
        self.until()
    }

    pub fn on(&self) -> bool {
        self.0.load(Ordering::Relaxed) > mono_ms()
    }

    /// By this computer's clock, UTC.
    pub fn until(&self) -> Option<u64> {
        let left = self.0.load(Ordering::Relaxed).checked_sub(mono_ms())?;
        (left > 0).then(|| utc_ms() + left)
    }
}

/// A look that took more than this part of its period is made less often.
const SHARE: u32 = 50;
const MOST: u32 = 8;

/// When the next look at one thing is due. A dear one slows itself down.
#[derive(Debug)]
pub struct Pace {
    usual: Duration,
    detail: Duration,
    slower: u32,
    last: Option<Instant>,
}

impl Pace {
    pub fn new(usual: Duration, detail: Duration) -> Pace {
        Pace {
            usual,
            detail,
            slower: 1,
            last: None,
        }
    }

    pub fn every(&self, detail: bool) -> Duration {
        let base = if detail { self.detail } else { self.usual };
        base * self.slower
    }

    /// How long until the next one; zero: now.
    pub fn left(&self, detail: bool, now: Instant) -> Duration {
        let every = self.every(detail);
        let since = self.last.map(|last| now.saturating_duration_since(last));
        since.map_or(Duration::ZERO, |since| every.saturating_sub(since))
    }

    /// It began at `at` and took so long.
    pub fn took(&mut self, at: Instant, took: Duration, detail: bool) {
        self.last = Some(at);
        if took * SHARE > self.every(detail) {
            self.slower = (self.slower * 2).min(MOST);
        } else if self.slower > 1 && took * SHARE * 4 < self.every(detail) {
            self.slower /= 2;
        }
    }
}

// ---- a machine -------------------------------------------------------------------

/// This machine, for one thread: the system every 5 s and the processes every
/// 15 s, in detail every 1 s and 5 s.
pub struct Machine {
    pub collector: Collector,
    procs: Procs,
    system: Pace,
    processes: Pace,
}

/// One look: the cells of `MACHINE` and `SELF`, and now and then the processes.
pub struct Look {
    pub taken: Taken,
    pub top: Option<Top>,
}

impl Machine {
    pub fn new(folder: PathBuf) -> Machine {
        let secs = Duration::from_secs;
        Machine {
            collector: Collector::new(folder),
            procs: Procs::new(),
            system: Pace::new(secs(5), secs(1)),
            processes: Pace::new(secs(15), secs(5)),
        }
    }

    pub fn every_ms(&self, detail: bool) -> u64 {
        self.system.every(detail).as_millis() as u64
    }

    /// Until the next look is due.
    pub fn left(&self, detail: bool) -> Duration {
        self.system.left(detail, Instant::now())
    }

    /// `roots` is asked only when the processes are due.
    pub fn look(&mut self, roots: impl FnOnce() -> Vec<Root>, detail: bool) -> Look {
        let at = Instant::now();
        let taken = self.collector.take();
        self.system.took(at, at.elapsed(), detail);
        let at = Instant::now();
        let mut top = None;
        // (A little early rather than a whole round late.)
        if self.processes.left(detail, at) <= self.system.every(detail) / 2 {
            top = self.procs.look(&roots(), std::process::id());
            self.collector.threads(self.procs.own_threads());
            self.processes.took(at, at.elapsed(), detail);
        }
        Look { taken, top }
    }
}

// ---- a series --------------------------------------------------------------------

/// One series of this run: its history and its rules.
pub struct Series {
    pub history: History,
    watch: Watch,
    header: Vec<&'static str>,
    started: Instant,
    seq: u64,
}

impl Series {
    /// `dir`: a folder for this series alone, or memory only.
    pub fn open(
        dir: Option<PathBuf>,
        header: Vec<&'static str>,
        rules: rules::Limits,
        kept: history::Limits,
    ) -> Series {
        let now = utc_ms();
        let run = history::new_run(now);
        Series {
            history: History::open(dir, run.clone(), &header, kept, now),
            watch: Watch::new(run, rules),
            header,
            started: Instant::now(),
            seq: 0,
        }
    }

    /// The next row. `new_calls`: durations since the last row; `so_far`: those
    /// of this minute, for the rules. The first look has a span of 0.
    pub fn put(
        &mut self,
        v: Vec<Cell>,
        span: u64,
        new_calls: Vec<Calls>,
        so_far: &[Calls],
        top: Option<Top>,
    ) {
        self.seq += 1;
        let row = Row {
            seq: self.seq,
            at: utc_ms(),
            up: self.started.elapsed().as_millis() as u64,
            span,
            v,
        };
        self.watch.fixed(&self.history.about().fixed);
        for event in self.watch.step(&self.header, &row, so_far, top.as_ref()) {
            self.history.put_event(event);
        }
        if let Some(top) = top {
            self.history.set_top(top);
        }
        self.history.push(row);
        self.history.push_calls(new_calls);
    }

    /// Hands what is due to the writer; the lock of `of` is not held while it writes.
    pub fn write_by(of: &Arc<Mutex<Series>>, writer: &Writer) {
        let batch = lock(of).history.due(utc_ms());
        if let Some(batch) = batch {
            let there = Arc::clone(of);
            writer.write(batch, move |outcome| lock(&there).history.done(outcome));
        }
    }

    /// At an orderly stop, on the caller's thread.
    pub fn stop(of: &Mutex<Series>) {
        let batch = lock(of).history.last_batch(utc_ms());
        if let Some(batch) = batch {
            let outcome = batch.write();
            lock(of).history.done(outcome);
        }
    }
}

// ---- the disk --------------------------------------------------------------------

type Work = Box<dyn FnOnce() + Send>;
type Done = Box<dyn FnOnce(history::Outcome) + Send>;

/// The only thread that touches the disk. When that hangs, what comes is given
/// back at once: measuring goes on.
#[derive(Clone)]
pub struct Writer(SyncSender<Work>);

/// Batches that may wait: one for each series is out at most.
const WAITING: usize = 16;

impl Writer {
    /// `spawn` starts the thread (the server has its own way to).
    pub fn start(spawn: impl FnOnce(Work) -> std::io::Result<()>) -> std::io::Result<Writer> {
        let (tx, rx) = sync_channel::<Work>(WAITING);
        spawn(Box::new(move || rx.into_iter().for_each(|work| work())))?;
        Ok(Writer(tx))
    }

    fn write(&self, batch: Batch, done: impl FnOnce(history::Outcome) + Send + 'static) {
        // (Shared, so that a batch that does not fit comes back.)
        let job = Arc::new(Mutex::new(Some((batch, Box::new(done) as Done))));
        let own = Arc::clone(&job);
        let sent = self.0.try_send(Box::new(move || {
            let taken = lock(&own).take();
            if let Some((batch, done)) = taken {
                done(batch.write());
            }
        }));
        if let Err(TrySendError::Full(_) | TrySendError::Disconnected(_)) = sent {
            let taken = lock(&job).take();
            if let Some((batch, done)) = taken {
                done(batch.give_up());
            }
        }
    }

    /// Runs `work` after what was handed over before it, for the rest that has to
    /// do with files. `false`: the writer is behind, and it is not run.
    pub fn run(&self, work: impl FnOnce() + Send + 'static) -> bool {
        self.0.try_send(Box::new(work)).is_ok()
    }

    /// Has the room on the disk looked at; skipped when the writer is behind.
    pub fn look_at(&self, space: Space) {
        let _ = self.0.try_send(Box::new(move || space.look()));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::wire::{desk_header, DESK_OWN};

    fn spawned(work: Work) -> std::io::Result<()> {
        std::thread::Builder::new().spawn(work).map(drop)
    }

    #[test]
    fn a_dear_look_is_made_less_often_and_comes_back() {
        let ms = Duration::from_millis;
        let mut pace = Pace::new(ms(5000), ms(1000));
        let at = Instant::now();
        assert_eq!(pace.left(false, at), Duration::ZERO);
        pace.took(at, ms(30), true);
        assert_eq!(pace.every(true), ms(2000));
        for _ in 0..9 {
            pace.took(at, ms(3000), false);
        }
        assert_eq!(pace.every(false), ms(40_000));
        for _ in 0..9 {
            pace.took(at, ms(1), false);
        }
        assert_eq!(pace.every(false), ms(5000));
        assert_eq!(pace.left(false, at + ms(2000)), ms(3000));
    }

    #[test]
    fn detail_ends_by_itself_and_at_once_when_told() {
        let detail = Detail::default();
        assert!(!detail.on() && detail.until().is_none());
        let until = detail.set(true).expect("it runs");
        assert!(detail.on() && until.abs_diff(utc_ms() + DETAIL_MS) < 1000);
        assert_eq!(detail.set(false), None);
        assert!(!detail.on());
    }

    #[test]
    fn a_machine_is_looked_at_kept_and_written_away_from_the_lock() {
        let dir = std::env::temp_dir().join(history::new_run(1));
        let series = || {
            let kept = history::Limits {
                write_ms: 0,
                ..Default::default()
            };
            Series::open(
                Some(dir.join("desk")),
                desk_header(),
                Default::default(),
                kept,
            )
        };
        let writer = Writer::start(spawned).unwrap();
        let of = Arc::new(Mutex::new(series()));
        let mut machine = Machine::new(dir.clone());
        writer.look_at(machine.collector.space());
        for _ in 0..3 {
            let look = machine.look(Vec::new, true);
            let mut v = look.taken.v;
            v.extend([None; DESK_OWN.len()]);
            lock(&of).put(v, look.taken.span_ms, Vec::new(), &[], look.top);
            Series::write_by(&of, &writer);
        }
        // (What is with the writer holds the folder.)
        let (done, is_done) = std::sync::mpsc::channel();
        assert!(writer.run(move || done.send(()).unwrap()));
        is_done.recv().unwrap();
        Series::stop(&of);
        assert_eq!(lock(&of).history.seq(), 3);
        // Its run ended: the next one has its rows.
        let run = lock(&of).history.run().to_string();
        drop(of);
        let again = series();
        let rows = again.history.rows(0, u64::MAX);
        assert_eq!(rows.len(), 3, "of {run}: {:?}", again.history.state());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
