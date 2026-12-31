//! How long calls took, by group and part, until the engine takes them.
//!
//! On the hot path: one short lock over a map in memory, nothing else. What is
//! kept is bounded by the groups, the parts and the buckets, not by the calls.

use std::collections::{BTreeMap, VecDeque};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use crate::hist::Hist;
use crate::rules::long;
use crate::wire::{Calls, Group, Part};

/// How a call ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
    Answered,
    /// No answer in time.
    Timeout,
    /// Given up by who asked.
    Cancelled,
    /// Refused, or its connection broke.
    Error,
}

/// The calls of one kind of asker, from one [`Meter::take`] to the next.
#[derive(Default)]
pub struct Meter(Mutex<State>);

#[derive(Default)]
struct State {
    calls: BTreeMap<(Group, Part), Calls>,
    /// Those without an end yet; the first is the oldest.
    open: BTreeMap<u64, Instant>,
    /// Those of them that take long by nature.
    long: usize,
    next: u64,
}

impl State {
    fn of(&mut self, group: Group, part: Part) -> &mut Calls {
        self.calls.entry((group, part)).or_insert_with(|| Calls {
            group,
            part,
            hist: Hist::default(),
            timeouts: 0,
            cancelled: 0,
            errors: 0,
            unsplit: 0,
        })
    }
}

/// The calls that are open now.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct OpenCalls {
    pub n: usize,
    /// Of those that should be short; 0 when there is none. Git, archives and
    /// files may take minutes, and are judged by what they took.
    pub oldest_ms: u64,
}

impl Meter {
    fn lock(&self) -> MutexGuard<'_, State> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// A call begins; it is open until the guard goes.
    pub fn open(self: &Arc<Self>, group: Group) -> Open {
        let mut state = self.lock();
        let id = (!long(group)).then_some(state.next);
        match id {
            Some(id) => {
                state.next += 1;
                state.open.insert(id, Instant::now());
            }
            None => state.long += 1,
        }
        Open {
            meter: self.clone(),
            id,
        }
    }

    /// One part of one call took so long.
    pub fn done(&self, group: Group, part: Part, us: u64) {
        self.parts(group, &[(part, us)]);
    }

    /// Several parts of one call.
    pub fn parts(&self, group: Group, parts: &[(Part, u64)]) {
        let mut state = self.lock();
        for (part, us) in parts {
            state.of(group, *part).hist.add(*us);
        }
    }

    /// A call is over after `us`, with an answer or without.
    pub fn ended(&self, group: Group, how: Outcome, us: u64) {
        let mut state = self.lock();
        let calls = state.of(group, Part::Whole);
        calls.hist.add(us);
        match how {
            Outcome::Answered => {}
            Outcome::Timeout => calls.timeouts += 1,
            Outcome::Cancelled => calls.cancelled += 1,
            Outcome::Error => calls.errors += 1,
        }
    }

    /// An answered call whose parts nobody told.
    pub fn unsplit(&self, group: Group) {
        self.lock().of(group, Part::Whole).unsplit += 1;
    }

    pub fn open_calls(&self) -> OpenCalls {
        let state = self.lock();
        let oldest = state.open.first_key_value().map(|(_, at)| at.elapsed());
        OpenCalls {
            n: state.open.len() + state.long,
            oldest_ms: oldest.map_or(0, |d| d.as_millis() as u64),
        }
    }

    /// What was measured since the last time, which begins the next minute.
    pub fn take(&self) -> Vec<Calls> {
        let calls = std::mem::take(&mut self.lock().calls);
        calls.into_values().collect()
    }

    /// The same without ending the minute.
    pub fn look(&self) -> Vec<Calls> {
        self.lock().calls.values().cloned().collect()
    }
}

/// A call under way.
pub struct Open {
    meter: Arc<Meter>,
    /// `None`: a long one.
    id: Option<u64>,
}

impl Drop for Open {
    fn drop(&mut self) {
        let mut state = self.meter.lock();
        match self.id {
            Some(id) => drop(state.open.remove(&id)),
            None => state.long -= 1,
        }
    }
}

/// What is kept by a number until the other side has told its part: for
/// so long, and so many of them. The clock is the caller's.
pub struct Kept<T> {
    ttl: Duration,
    most: usize,
    /// In the order they came.
    all: VecDeque<(u64, Instant, T)>,
}

impl<T> Kept<T> {
    pub fn new(ttl: Duration, most: usize) -> Kept<T> {
        Kept {
            ttl,
            most,
            all: VecDeque::new(),
        }
    }

    /// Keep `what`; the oldest comes back when there are too many.
    pub fn put(&mut self, number: u64, what: T, now: Instant) -> Option<(u64, T)> {
        self.all.push_back((number, now, what));
        let over = self.all.len() > self.most;
        let (number, _, what) = over.then(|| self.all.pop_front()).flatten()?;
        Some((number, what))
    }

    pub fn take(&mut self, number: u64) -> Option<T> {
        // (Mostly the newest.)
        let at = self.all.iter().rposition(|(n, ..)| *n == number)?;
        self.all.remove(at).map(|(.., what)| what)
    }

    /// Those whose time is over.
    pub fn expired(&mut self, now: Instant) -> Vec<(u64, T)> {
        let late = |at: Instant| now.saturating_duration_since(at) >= self.ttl;
        let n = self.all.iter().take_while(|(_, at, _)| late(*at)).count();
        self.all.drain(..n).map(|(n, _, what)| (n, what)).collect()
    }

    /// All of them.
    pub fn clear(&mut self) -> Vec<(u64, T)> {
        self.all.drain(..).map(|(n, _, what)| (n, what)).collect()
    }

    pub fn len(&self) -> usize {
        self.all.len()
    }

    pub fn is_empty(&self) -> bool {
        self.all.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_minute_is_taken_once_and_can_be_looked_at_before() {
        let meter = Meter::default();
        for ms in 1..=10 {
            meter.parts(
                Group::Act,
                &[(Part::Slot, ms * 1000), (Part::Rest, ms * 2000)],
            );
            meter.ended(Group::Act, Outcome::Answered, ms * 3000);
        }
        meter.ended(Group::Open, Outcome::Timeout, 15_000_000);
        meter.ended(Group::Open, Outcome::Cancelled, 5);
        meter.ended(Group::Open, Outcome::Error, 5);
        meter.unsplit(Group::Open);
        let seen = meter.look();
        assert_eq!(seen, meter.take());
        assert!(meter.look().is_empty());
        let of = |group, part| {
            let found = seen.iter().find(|c| c.group == group && c.part == part);
            found.unwrap()
        };
        assert_eq!(of(Group::Act, Part::Rest).hist.max_us, 20_000);
        assert_eq!(of(Group::Act, Part::Whole).hist.n, 10);
        let open = of(Group::Open, Part::Whole);
        assert_eq!(
            (
                open.hist.n,
                open.timeouts,
                open.cancelled,
                open.errors,
                open.unsplit
            ),
            (3, 1, 1, 1, 1)
        );
    }

    #[test]
    fn a_call_is_open_until_its_guard_goes() {
        let meter = Arc::new(Meter::default());
        assert_eq!(meter.open_calls(), OpenCalls::default());
        let first = meter.open(Group::Act);
        std::thread::sleep(Duration::from_millis(30));
        let second = meter.open(Group::Act);
        let now = meter.open_calls();
        assert!(now.n == 2 && now.oldest_ms >= 30, "{now:?}");
        drop(first);
        assert_eq!(meter.open_calls().n, 1);
        drop(second);
        assert_eq!(meter.open_calls(), OpenCalls::default());
    }

    #[test]
    fn a_call_that_is_long_by_nature_is_open_and_not_the_oldest() {
        let meter = Arc::new(Meter::default());
        let methods = [
            "deck.uplink.pull",
            "deck.archive.delete",
            "deck.archive.scan",
            "deck.transfer.import.write",
        ];
        let long = methods.map(|method| meter.open(crate::wire::group_of(method)));
        std::thread::sleep(Duration::from_millis(30));
        let now = meter.open_calls();
        assert_eq!((now.n, now.oldest_ms), (4, 0));
        let _short = meter.open(Group::Act);
        std::thread::sleep(Duration::from_millis(5));
        let now = meter.open_calls();
        assert!(now.n == 5 && (5..30).contains(&now.oldest_ms), "{now:?}");
        drop(long);
        assert_eq!(meter.open_calls().n, 1);
    }

    #[test]
    fn what_is_kept_goes_after_its_time_or_when_there_are_too_many() {
        let began = Instant::now();
        let at = |ms| began + Duration::from_millis(ms);
        let mut kept = Kept::new(Duration::from_secs(2), 3);
        for n in 0..3 {
            assert_eq!(kept.put(n, n * 10, at(n * 1000)), None);
        }
        assert_eq!(kept.put(3, 30, at(3000)), Some((0, 0)));
        assert_eq!((kept.take(2), kept.take(2)), (Some(20), None));
        assert!(kept.expired(at(2999)).is_empty());
        assert_eq!(kept.expired(at(3000)), [(1, 10)]);
        assert_eq!(kept.clear(), [(3, 30)]);
        for n in 0..10_000 {
            kept.put(n, 0, at(0));
        }
        assert_eq!(kept.len(), 3);
    }
}
