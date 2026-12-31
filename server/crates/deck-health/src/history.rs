//! What was measured, kept in bounded memory and on a bounded disk (ADR 0020,
//! "History"), and read by cursor.
//!
//! One [`History`] is one series: `node` on a server, on Deck `desk` and one
//! for each `link`. Putting something in is quick and never touches the disk:
//! [`History::due`] gives a [`Batch`] that a writer's thread writes without
//! any lock of the history, and [`History::done`] takes what came of it.
//!
//! * rows as measured: 15 minutes;
//! * minutes: 24 hours; quarters of an hour: 7 days. Both begin at even times,
//!   and a row belongs to the minute its `at` is in;
//! * events: 7 days.
//!
//! [`Copy`] is the other side: what Deck has fetched of a node's history.

mod copy;
mod disk;
mod limiter;
mod pack;
mod read;
#[cfg(test)]
mod tests;

pub use copy::{Copy, Gap};
pub use disk::{Batch, Outcome, Trouble};
pub use limiter::Limiter;
pub use read::{gaps_in_aggs, gaps_in_rows, page_max, CALLS};

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::hash::{BuildHasher, Hash, Hasher};
use std::path::PathBuf;
use std::sync::Arc;

use crate::rules::end_unseen;
use crate::wire::{About, Calls, Caps, Event, Row, Top};
use disk::{Delta, Loaded, Place};
use pack::{add_calls, Packed, Sums};

pub const MINUTE_MS: u64 = 60_000;
pub const QUARTER_MS: u64 = 15 * MINUTE_MS;
const DAY_MS: u64 = 24 * 60 * MINUTE_MS;
/// So often a folder that another process has is asked for. After an update
/// that is the old server, which ends a moment later.
const TAKEN_MS: u64 = 5000;

/// How much is kept, and how often it is written. Its own, not deck-usage's.
#[derive(Debug, Clone)]
pub struct Limits {
    /// Rows as measured, by time and by number (in detail there is one a
    /// second).
    pub raw_ms: u64,
    pub raw_rows: usize,
    pub minutes_ms: u64,
    pub quarters_ms: u64,
    pub events: usize,
    /// Between two batches.
    pub write_ms: u64,
    /// An event writes at once, but not more often than this.
    pub event_ms: u64,
    /// The rows before an event that are written with it, and how many such
    /// rows a day may cost.
    pub before_event_ms: u64,
    pub raw_day_rows: usize,
    /// All files of the folder, in bytes.
    pub quota: u64,
}

impl Default for Limits {
    fn default() -> Self {
        Limits {
            raw_ms: QUARTER_MS,
            raw_rows: 1000,
            minutes_ms: DAY_MS,
            quarters_ms: 7 * DAY_MS,
            events: 200,
            write_ms: 5 * MINUTE_MS,
            event_ms: 30_000,
            before_event_ms: 2 * MINUTE_MS,
            raw_day_rows: 3000,
            quota: 32 * 1024 * 1024,
        }
    }
}

/// How the files are, for whoever tells that history is reduced.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DiskState {
    /// Why nothing is written at the moment.
    pub trouble: Option<Trouble>,
    /// What was found broken when the files were read; it was left out.
    pub bad_lines: u64,
    pub bad_files: u64,
    /// Minutes that will be missing after a restart, and rows of before an
    /// event that were not written.
    pub lost_minutes: u64,
    pub lost_rows: u64,
    /// Bytes since the start.
    pub written: u64,
}

/// The rows of one run, and which of them are on the disk.
#[derive(Debug, Default)]
struct RunRows {
    run: String,
    rows: VecDeque<(Row, bool)>,
}

#[derive(Debug)]
struct Kept {
    event: Event,
    /// The row that comes next was `mark` when it changed. 0: an earlier run's.
    mark: u64,
    changed: u64,
    unsaved: bool,
    saved_at: Option<u64>,
}

#[derive(Debug)]
struct Open {
    at: u64,
    first: u64,
    sums: Sums,
}

#[derive(Debug)]
pub struct History {
    limits: Limits,
    about: About,
    every_ms: u64,
    detail_until: Option<u64>,
    /// The oldest first; the last one is this run, also while it is empty.
    runs: Vec<RunRows>,
    /// The minute that is not over.
    open: Option<Open>,
    calls: Vec<Calls>,
    last_calls: Vec<Calls>,
    minutes: BTreeMap<u64, Packed>,
    quarters: BTreeMap<u64, Packed>,
    /// Quarters whose minutes changed.
    changed: BTreeSet<u64>,
    events: BTreeMap<String, Kept>,
    top: Option<Top>,
    // What the files do not have yet.
    place: Option<Arc<Place>>,
    state: DiskState,
    new_minutes: VecDeque<Delta>,
    new_quarters: BTreeSet<u64>,
    /// An event began: the rows since then are wanted.
    raw_from: Option<u64>,
    /// The day, and how many rows it has cost.
    raw_day: (u64, usize),
    next: u64,
    tried: u64,
    /// A batch is with the writer.
    out: bool,
}

/// A name for one start of the measuring process.
pub fn new_run(now: u64) -> String {
    // (Its keys are random.)
    let id = std::hash::RandomState::new().hash_one((now, std::process::id()));
    format!("{now:x}-{:08x}", id as u32)
}

fn floor(at: u64, step: u64) -> u64 {
    at - at % step
}

fn merge_into(all: &mut BTreeMap<u64, Packed>, agg: &crate::wire::Agg, cols: usize) {
    let pack = match all.get(&agg.at) {
        None => Packed::of(agg),
        Some(there) => {
            let mut sums = Sums::new(cols);
            sums.add_agg(&there.agg(agg.at));
            sums.add_agg(agg);
            Packed::of(&sums.agg(agg.at))
        }
    };
    all.insert(agg.at, pack);
}

impl History {
    /// Reads what earlier runs left in `dir` (`None`: memory only), a folder
    /// for this series alone. Never fails: [`History::state`] tells what could
    /// not be read or written. `now` is UTC, as everywhere here.
    pub fn open(
        dir: Option<PathBuf>,
        run: String,
        header: &[&str],
        limits: Limits,
        now: u64,
    ) -> History {
        let mut history = History {
            about: About {
                header: header.iter().map(|c| c.to_string()).collect(),
                ..About::default()
            },
            every_ms: 5000,
            detail_until: None,
            runs: vec![RunRows {
                run,
                rows: VecDeque::new(),
            }],
            open: None,
            calls: Vec::new(),
            last_calls: Vec::new(),
            minutes: BTreeMap::new(),
            quarters: BTreeMap::new(),
            changed: BTreeSet::new(),
            events: BTreeMap::new(),
            top: None,
            place: None,
            state: DiskState::default(),
            new_minutes: VecDeque::new(),
            new_quarters: BTreeSet::new(),
            raw_from: None,
            raw_day: (0, 0),
            next: now + limits.write_ms,
            tried: 0,
            out: false,
            limits,
        };
        history.set_about(Caps::new(), BTreeMap::new());
        if let Some(dir) = dir {
            let (place, trouble) = Place::open(dir);
            let mut loaded = disk::load(&place.dir, &history.about.header, &history.limits, now);
            if trouble.is_some() {
                // (It is read again when the folder is ours: not twice.)
                loaded.made.clear();
            }
            history.place = Some(Arc::new(place));
            history.state.trouble = trouble;
            history.take_loaded(loaded, now, trouble.is_none());
        }
        history
    }

    /// Why columns are `null` for good, and the figures that hardly change.
    pub fn set_about(&mut self, caps: Caps, fixed: BTreeMap<String, i64>) {
        self.about.caps = caps;
        self.about.fixed = fixed;
        let said = (&self.about.header, &self.about.caps, &self.about.fixed);
        let said = serde_json::to_string(&said);
        let mut h = std::hash::DefaultHasher::new();
        said.unwrap_or_default().hash(&mut h);
        self.about.hash = format!("{:016x}", h.finish());
    }

    /// How often it is measured now, and until when in detail: for the pages.
    pub fn set_pace(&mut self, every_ms: u64, detail_until: Option<u64>) {
        self.every_ms = every_ms;
        self.detail_until = detail_until;
    }

    /// What all files may take from the next batch on.
    pub fn set_quota(&mut self, bytes: u64) {
        self.limits.quota = bytes;
    }

    pub fn quota(&self) -> u64 {
        self.limits.quota
    }

    pub fn every_ms(&self) -> u64 {
        self.every_ms
    }

    pub fn about(&self) -> &About {
        &self.about
    }

    pub fn state(&self) -> &DiskState {
        &self.state
    }

    pub fn run(&self) -> &str {
        &self.own().run
    }

    pub fn top(&self) -> Option<&Top> {
        self.top.as_ref()
    }

    fn own(&self) -> &RunRows {
        // (There is always one.)
        &self.runs[self.runs.len() - 1]
    }

    fn own_mut(&mut self) -> &mut RunRows {
        let last = self.runs.len() - 1;
        &mut self.runs[last]
    }

    /// The newest row of this run, 0 for none.
    pub fn seq(&self) -> u64 {
        self.own().rows.back().map_or(0, |(r, _)| r.seq)
    }

    /// Takes a finished row; one that is not newer than the last is ignored.
    pub fn push(&mut self, mut row: Row) {
        if row.seq <= self.seq() {
            return;
        }
        row.v.resize(self.about.header.len(), None);
        let minute = floor(row.at, MINUTE_MS);
        if self.open.as_ref().is_some_and(|o| o.at != minute) {
            self.close_minute();
        }
        let cols = self.about.header.len();
        let open = self.open.get_or_insert_with(|| Open {
            at: minute,
            first: row.seq,
            sums: Sums::new(cols),
        });
        open.sums.add_row(row.span, &row.v);
        self.close_quarters(minute);
        let (at, up) = (row.at, row.up);
        self.own_mut().rows.push_back((row, false));
        self.trim(at, up);
    }

    /// Durations since the last time; they go to the minute that is open.
    pub fn push_calls(&mut self, calls: Vec<Calls>) {
        add_calls(&mut self.calls, &calls);
    }

    /// A new event, or one that changed: the same id takes its place.
    pub fn put_event(&mut self, event: Event) {
        let newest = self.own().rows.back().map_or(event.began, |(r, _)| r.at);
        let there = self.events.get(&event.id);
        if there.is_some_and(|k| k.event == event) {
            return;
        }
        if there.is_none() {
            let from = event.began.min(newest);
            let from = from.saturating_sub(self.limits.before_event_ms);
            self.raw_from = Some(self.raw_from.map_or(from, |f| f.min(from)));
        }
        let kept = Kept {
            mark: self.seq() + 1,
            changed: newest.max(event.ended.unwrap_or(event.peak)),
            unsaved: true,
            saved_at: there.and_then(|k| k.saved_at),
            event,
        };
        self.events.insert(kept.event.id.clone(), kept);
        while self.events.len() > self.limits.events {
            let oldest = self
                .events
                .values()
                .min_by_key(|k| (k.event.ended.is_none(), k.event.began));
            let Some(id) = oldest.map(|k| k.event.id.clone()) else {
                break;
            };
            self.events.remove(&id);
        }
    }

    pub fn set_top(&mut self, top: Top) {
        self.top = Some(top);
    }

    fn close_minute(&mut self) {
        let Some(mut open) = self.open.take() else {
            return;
        };
        self.last_calls = std::mem::take(&mut self.calls);
        open.sums.add_calls(&self.last_calls);
        let agg = open.sums.agg(open.at);
        merge_into(&mut self.minutes, &agg, self.about.header.len());
        self.changed.insert(floor(open.at, QUARTER_MS));
        self.owe(Delta {
            at: open.at,
            first: open.first,
            pack: Packed::of(&agg),
        });
    }

    /// Notes what the files have to get; no more than they would keep.
    fn owe(&mut self, minute: Delta) {
        if self.place.is_none() {
            return;
        }
        self.new_minutes.push_back(minute);
        while self.new_minutes.len() as u64 > self.limits.minutes_ms / MINUTE_MS {
            self.new_minutes.pop_front();
            self.state.lost_minutes += 1;
        }
    }

    /// Adds up the quarters that ended before this minute.
    fn close_quarters(&mut self, minute: u64) {
        let over: Vec<u64> = self
            .changed
            .iter()
            .copied()
            .filter(|q| q + QUARTER_MS <= minute)
            .collect();
        for q in over {
            self.changed.remove(&q);
            let mut sums = Sums::new(self.about.header.len());
            for (at, pack) in self.minutes.range(q..q + QUARTER_MS) {
                sums.add_agg(&pack.agg(*at));
            }
            // Some of its minutes may be gone from the files: the more counts.
            let had = self.quarters.get(&q).map_or(0, |p| p.agg(q).rows);
            if sums.rows > had {
                self.quarters.insert(q, Packed::of(&sums.agg(q)));
                if self.place.is_some() {
                    self.new_quarters.insert(q);
                }
            }
        }
    }

    fn trim(&mut self, now: u64, up: u64) {
        let raw_ms = self.limits.raw_ms;
        let last = self.runs.len() - 1;
        for (i, run) in self.runs.iter_mut().enumerate() {
            // Of this run by its own clock: the other one may be set.
            let old = |r: &Row| (i == last && r.up + raw_ms < up) || r.at + raw_ms < now;
            while run.rows.len() > 1 && run.rows.front().is_some_and(|(r, _)| old(r)) {
                run.rows.pop_front();
            }
            if i != last && (up > raw_ms || run.rows.front().is_some_and(|(r, _)| old(r))) {
                run.rows.clear();
            }
        }
        let mut many = self.runs.iter().map(|r| r.rows.len()).sum::<usize>();
        for run in &mut self.runs {
            while many > self.limits.raw_rows && run.rows.pop_front().is_some() {
                many -= 1;
            }
        }
        let own = self.runs.pop();
        self.runs.retain(|r| !r.rows.is_empty());
        self.runs.extend(own);
        // Whole quarters only: what is read is the minutes or the quarter.
        let oldest = floor(now.saturating_sub(self.limits.minutes_ms), QUARTER_MS);
        drop_before(&mut self.minutes, oldest);
        let oldest = floor(now.saturating_sub(self.limits.quarters_ms), QUARTER_MS);
        drop_before(&mut self.quarters, oldest);
        let kept = |k: &Kept| k.changed >= oldest || (k.event.ended.is_none() && k.mark > 0);
        self.events.retain(|_, k| kept(k));
    }

    // ---- the files ---------------------------------------------------------------

    /// What is to be written now, if anything: every five minutes, and soon
    /// after an event began. One at a time; the writer's result goes to
    /// [`History::done`].
    pub fn due(&mut self, now: u64) -> Option<Batch> {
        // (Also when the clock was set back.)
        let regular = now >= self.next || now + self.limits.write_ms < self.next;
        let event = self.raw_from.is_some()
            && self.state.trouble.is_none()
            && now.abs_diff(self.tried) >= self.limits.event_ms;
        let taken =
            self.state.trouble == Some(Trouble::Taken) && now.abs_diff(self.tried) >= TAKEN_MS;
        if self.place.is_none() || self.out || !(regular || event || taken) {
            return None;
        }
        if taken && !regular {
            // Only asks for the folder. What there is to write has its time.
            self.tried = now;
            self.out = true;
            return self.batch_of(now, Vec::new(), None, Vec::new(), Vec::new());
        }
        self.next = now + self.limits.write_ms;
        self.tried = now;
        self.batch(now, false)
    }

    /// Everything that is not on the disk, for an orderly stop.
    pub fn last_batch(&mut self, now: u64) -> Option<Batch> {
        self.close_minute();
        self.batch(now, true)
    }

    fn batch(&mut self, now: u64, last: bool) -> Option<Batch> {
        self.place.as_ref()?;
        let raw_from = self.raw_from.take();
        let mut raw = Vec::new();
        let from = if last { Some(0) } else { raw_from };
        if let Some(from) = from {
            let day = now / DAY_MS;
            if self.raw_day.0 != day {
                self.raw_day = (day, 0);
            }
            let most = self.limits.raw_day_rows.saturating_sub(self.raw_day.1);
            let wanted: Vec<_> = self
                .own_mut()
                .rows
                .iter_mut()
                .filter(|(r, saved)| !saved && r.at >= from)
                .collect();
            // The newest are nearest to what went wrong.
            let skip = match last {
                true => 0,
                false => wanted.len().saturating_sub(most),
            };
            for (row, saved) in wanted.into_iter().skip(skip) {
                *saved = true;
                raw.push(row.clone());
            }
            self.raw_day.1 += raw.len();
            self.state.lost_rows += skip as u64;
        }
        let quarters = std::mem::take(&mut self.new_quarters)
            .into_iter()
            .filter_map(|q| Some((q, self.quarters.get(&q)?.clone())))
            .collect();
        let mut events = Vec::new();
        for kept in self.events.values_mut().filter(|k| k.unsaved) {
            // One that goes on may have a higher peak each time.
            let soon = kept.event.ended.is_none()
                && kept
                    .saved_at
                    .is_some_and(|at| now.abs_diff(at) < QUARTER_MS);
            if last || !soon {
                kept.unsaved = false;
                kept.saved_at = Some(now);
                events.push(kept.event.clone());
            }
        }
        let mut batch = self.batch_of(now, raw, raw_from, quarters, events)?;
        batch.minutes = std::mem::take(&mut self.new_minutes).into();
        let some = !batch.raw.is_empty()
            || !batch.minutes.is_empty()
            || !batch.quarters.is_empty()
            || !batch.events.is_empty();
        self.out |= some;
        some.then_some(batch)
    }

    fn batch_of(
        &self,
        now: u64,
        raw: Vec<Row>,
        raw_from: Option<u64>,
        quarters: Vec<(u64, Packed)>,
        events: Vec<Event>,
    ) -> Option<Batch> {
        Some(Batch {
            place: self.place.clone()?,
            run: self.run().to_string(),
            header: self.about.header.clone(),
            limits: self.limits.clone(),
            now,
            raw,
            raw_from,
            minutes: Vec::new(),
            quarters,
            events,
        })
    }

    /// What came of a batch. What could not be written is tried again with
    /// the next one, as long as there is room for it.
    pub fn done(&mut self, outcome: Outcome) {
        self.out = false;
        self.state.written += outcome.bytes;
        self.state.trouble = outcome.trouble;
        let left = outcome.left;
        if let Some(loaded) = outcome.loaded {
            // Until now the folder was another process's. Of this run it has
            // nothing, so all that was measured since comes on top.
            self.minutes.clear();
            self.quarters.clear();
            let own = self.runs.pop();
            self.runs.clear();
            self.runs.extend(own);
            let mine: Vec<Delta> = outcome
                .wrote
                .iter()
                .chain(&left.minutes)
                .chain(&self.new_minutes)
                .cloned()
                .collect();
            self.take_loaded(loaded, left.now, true);
            for d in mine {
                merge_into(
                    &mut self.minutes,
                    &d.pack.agg(d.at),
                    self.about.header.len(),
                );
                self.changed.insert(floor(d.at, QUARTER_MS));
            }
        }
        let newer = std::mem::take(&mut self.new_minutes);
        for minute in left.minutes.into_iter().chain(newer) {
            self.owe(minute);
        }
        self.new_quarters
            .extend(left.quarters.iter().map(|(at, _)| *at));
        for event in &left.events {
            if let Some(kept) = self.events.get_mut(&event.id) {
                kept.unsaved = true;
                kept.saved_at = None;
            }
        }
        if !left.raw.is_empty() {
            let unsaved: BTreeSet<u64> = left.raw.iter().map(|r| r.seq).collect();
            for (row, saved) in &mut self.own_mut().rows {
                *saved &= !unsaved.contains(&row.seq);
            }
            self.raw_day.1 = self.raw_day.1.saturating_sub(unsaved.len());
        }
        if let Some(from) = left.raw_from {
            self.raw_from = Some(self.raw_from.map_or(from, |f| f.min(from)));
        }
    }

    /// `ours`: the folder is, so nobody else is still at work there.
    fn take_loaded(&mut self, loaded: Loaded, now: u64, ours: bool) {
        self.state.bad_lines += loaded.bad_lines;
        self.state.bad_files += loaded.bad_files;
        let own = self.runs.pop();
        self.runs = loaded.runs;
        self.runs.extend(own);
        self.minutes = loaded.minutes;
        self.quarters = loaded.quarters;
        self.changed
            .extend(self.minutes.keys().map(|at| floor(*at, QUARTER_MS)));
        loaded.made.into_iter().for_each(|d| self.owe(d));
        for mut event in loaded.events {
            let run = event.id.rsplit_once('/').map_or("", |(run, _)| run);
            // Nobody will tell the end of what went on when its run ended.
            let unseen = event.ended.is_none() && run != self.run();
            if unseen {
                let known = loaded.known.get(run).copied().unwrap_or(0);
                let at = known.max(event.peak);
                end_unseen(&mut event, at, now);
            }
            // What this run knows of it is newer.
            if self.events.get(&event.id).is_none_or(|k| k.mark == 0) {
                let kept = Kept {
                    mark: 0,
                    changed: event.ended.unwrap_or(event.peak),
                    // (With how long it was until this start.)
                    unsaved: unseen && ours,
                    saved_at: None,
                    event,
                };
                self.events.insert(kept.event.id.clone(), kept);
            }
        }
        while self.events.len() > self.limits.events {
            let oldest = self.events.values().min_by_key(|k| k.event.began);
            let Some(id) = oldest.map(|k| k.event.id.clone()) else {
                break;
            };
            self.events.remove(&id);
        }
        let up = self.own().rows.back().map_or(0, |(r, _)| r.up);
        self.trim(now, up);
        self.close_quarters(floor(now, MINUTE_MS));
    }
}

fn drop_before(all: &mut BTreeMap<u64, Packed>, oldest: u64) {
    while all.first_key_value().is_some_and(|(at, _)| *at < oldest) {
        all.pop_first();
    }
}
