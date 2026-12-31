//! The files of one series, in a folder of its own:
//!
//! * `minutes-<day>.jsonl`, `quarters-<day>.jsonl`: a line for each;
//! * `raw-<day>.jsonl`: rows as measured, those before an event and those of
//!   the last quarter of an hour before an orderly stop;
//! * `events-<day>.jsonl`: an event again whenever it changed, the last counts;
//! * `lock`: held by the one process that writes here.
//!
//! `<day>` is that of the writing, in days since 1970. Lines are only ever
//! added. The first line of a run in a file names the run and the columns of
//! what follows, so a file may have several headers.

use std::collections::{BTreeMap, HashSet};
use std::fs::{File, OpenOptions};
use std::io::{self, BufRead, BufReader, ErrorKind, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};

use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::pack::{Packed, Sums};
use super::{floor, merge_into, Limits, RunRows, DAY_MS, MINUTE_MS, QUARTER_MS};
use crate::hist::Hist;
use crate::wire::{Agg, Calls, Cell, Event, Group, Part, Row};
use crate::HEALTH_V;

/// Why nothing is written now. It is tried again.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Trouble {
    /// Another process has the folder.
    Taken,
    /// The quota is full and nothing old is left to give way.
    Quota,
    /// The batch never came to the disk ([`Batch::give_up`]).
    Late,
    Io(ErrorKind),
}

/// One folder; the writer's thread has it while it writes.
#[derive(Debug)]
pub(super) struct Place {
    pub(super) dir: PathBuf,
    inner: Mutex<Inner>,
}

#[derive(Debug, Default)]
struct Inner {
    /// Held as long as the history lives.
    lock: Option<File>,
    /// Files that have the header of this run.
    headed: HashSet<String>,
}

impl Place {
    /// The folder, and why it cannot be written.
    pub(super) fn open(dir: PathBuf) -> (Place, Option<Trouble>) {
        let (lock, trouble) = match lock(&dir) {
            Ok(file) => (Some(file), None),
            Err(t) => (None, Some(t)),
        };
        let inner = Mutex::new(Inner {
            lock,
            headed: HashSet::new(),
        });
        (Place { dir, inner }, trouble)
    }
}

fn lock(dir: &Path) -> Result<File, Trouble> {
    let io = |e: io::Error| Trouble::Io(e.kind());
    std::fs::create_dir_all(dir).map_err(io)?;
    let file = OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(dir.join("lock"))
        .map_err(io)?;
    match file.try_lock() {
        Ok(()) => Ok(file),
        Err(std::fs::TryLockError::WouldBlock) => Err(Trouble::Taken),
        Err(std::fs::TryLockError::Error(e)) => Err(io(e)),
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Tier {
    // The first one goes first when room is needed.
    Raw,
    Minutes,
    Events,
    Quarters,
}

impl Tier {
    fn name(self) -> &'static str {
        match self {
            Tier::Raw => "raw",
            Tier::Minutes => "minutes",
            Tier::Events => "events",
            Tier::Quarters => "quarters",
        }
    }

    fn of(path: &Path) -> Option<(u64, Tier)> {
        let stem = path.file_name()?.to_str()?.strip_suffix(".jsonl")?;
        let (name, day) = stem.split_once('-')?;
        let tier = [Tier::Raw, Tier::Minutes, Tier::Events, Tier::Quarters]
            .into_iter()
            .find(|t| t.name() == name)?;
        Some((day.parse().ok()?, tier))
    }

    fn keep_ms(self, limits: &Limits) -> u64 {
        match self {
            // Raw rows fill minutes that a killed process did not write.
            Tier::Raw | Tier::Minutes => limits.minutes_ms,
            Tier::Events | Tier::Quarters => limits.quarters_ms,
        }
    }
}

/// Our files, the oldest first.
fn files(dir: &Path) -> io::Result<Vec<(u64, Tier, PathBuf)>> {
    let mut all: Vec<_> = std::fs::read_dir(dir)?
        .flatten()
        .filter_map(|e| {
            let (day, tier) = Tier::of(&e.path())?;
            Some((day, tier, e.path()))
        })
        .collect();
    all.sort();
    Ok(all)
}

// ---- lines -----------------------------------------------------------------------

#[derive(Serialize, Deserialize)]
struct Head {
    v: u32,
    run: String,
    cols: Vec<String>,
}

/// `null`; one number: all rows had it; `[min, max, mean]` of all rows, or
/// with the number of those that knew it.
#[derive(Serialize, Deserialize)]
#[serde(untagged)]
enum Short {
    Same(i64),
    All([i64; 3]),
    Some([i64; 4]),
}

/// at, span, rows, number of its first row, columns, durations.
type AggLine = (u64, u64, u32, u64, Vec<Option<Short>>, Vec<Value>);
/// Group, part, `[n, sum, longest]`, buckets and their numbers in turn;
/// timeouts, cancelled, errors, unsplit, or nothing when there were none.
type CallsLine = (Group, Part, [u64; 3], Vec<u32>, Vec<u32>);
/// seq, at, up, span, columns.
type RowLine = (u64, u64, u64, u64, Vec<Cell>);

/// A part of a minute one run measured; two of the same minute add up.
#[derive(Debug, Clone)]
pub(super) struct Delta {
    pub(super) at: u64,
    /// Its first row, so that a line written twice counts once. 0: made of
    /// the rows an earlier run left.
    pub(super) first: u64,
    pub(super) pack: Packed,
}

fn agg_line(agg: Agg, first: u64) -> AggLine {
    let rows = i64::from(agg.rows);
    let short = |[min, max, mean, n]: [i64; 4]| match n == rows {
        true if min == max && min == mean => Short::Same(min),
        true => Short::All([min, max, mean]),
        false => Short::Some([min, max, mean, n]),
    };
    let calls = agg.calls.into_iter().filter_map(|c| {
        let h = c.hist;
        let mut counts = vec![c.timeouts, c.cancelled, c.errors, c.unsplit];
        if counts.iter().all(|n| *n == 0) {
            counts.clear();
        }
        let b = h.b.iter().flat_map(|(b, n)| [u32::from(*b), *n]).collect();
        let line: CallsLine = (c.group, c.part, [h.n, h.sum_us, h.max_us], b, counts);
        serde_json::to_value(line).ok()
    });
    let v = agg.v.into_iter().map(|c| c.map(short)).collect();
    (agg.at, agg.span, agg.rows, first, v, calls.collect())
}

/// `places`: where each column of the line stands now.
fn agg_of(line: AggLine, places: &[Option<usize>], cols: usize) -> (Agg, u64) {
    let (at, span, rows, first, cells, calls) = line;
    let n = i64::from(rows);
    let long = |s: Short| match s {
        Short::Same(v) => [v, v, v, n],
        Short::All([min, max, mean]) => [min, max, mean, n],
        Short::Some(all) => all,
    };
    let calls = calls.into_iter().filter_map(|v| {
        // A group of a newer version is left out, not the whole minute.
        let line: CallsLine = serde_json::from_value(v).ok()?;
        let (group, part, [n, sum_us, max_us], b, counts) = line;
        let count = |i: usize| counts.get(i).copied().unwrap_or(0);
        let b = b.chunks_exact(2).map(|b| (b[0] as u8, b[1])).collect();
        let hist = Hist {
            n,
            sum_us,
            max_us,
            b,
        };
        Some(Calls {
            group,
            part,
            hist,
            timeouts: count(0),
            cancelled: count(1),
            errors: count(2),
            unsplit: count(3),
        })
    });
    let agg = Agg {
        at,
        span,
        rows,
        v: moved(cells.into_iter().map(|c| c.map(long)), places, cols),
        calls: calls.collect(),
    };
    (agg, first)
}

fn moved<T: Clone>(
    cells: impl Iterator<Item = Option<T>>,
    places: &[Option<usize>],
    cols: usize,
) -> Vec<Option<T>> {
    let mut v = vec![None; cols];
    for (cell, place) in cells.zip(places) {
        if let Some(place) = place {
            v[*place] = cell;
        }
    }
    v
}

// ---- reading ---------------------------------------------------------------------

/// What the files had, already in the columns of now.
#[derive(Debug, Default)]
pub(super) struct Loaded {
    pub(super) runs: Vec<RunRows>,
    pub(super) minutes: BTreeMap<u64, Packed>,
    pub(super) quarters: BTreeMap<u64, Packed>,
    pub(super) events: Vec<Event>,
    /// Until when each run has left anything.
    pub(super) known: BTreeMap<String, u64>,
    /// Minutes that only rows were left of: not in the files yet.
    pub(super) made: Vec<Delta>,
    /// Lines, and whole files, that could not be read.
    pub(super) bad_lines: u64,
    pub(super) bad_files: u64,
}

fn until(known: &mut BTreeMap<String, u64>, run: &str, at: u64) {
    match known.get_mut(run) {
        Some(last) => *last = at.max(*last),
        None => drop(known.insert(run.to_string(), at)),
    }
}

/// Never fails: what cannot be read is counted and left out.
pub(super) fn load(dir: &Path, header: &[String], limits: &Limits, now: u64) -> Loaded {
    let mut all = Loaded::default();
    let files = match files(dir) {
        Ok(files) => files,
        Err(e) => {
            all.bad_files = u64::from(e.kind() != ErrorKind::NotFound);
            return all;
        }
    };
    let mut seen = HashSet::new();
    let mut rows: BTreeMap<String, BTreeMap<u64, Row>> = BTreeMap::new();
    // (A clock that was ahead once leaves times nobody has seen yet.)
    let fits = |at: u64, keep: u64| at.saturating_add(keep) >= now && at <= now + DAY_MS;
    for (_, tier, path) in files {
        let mut head: Option<(String, Vec<Option<usize>>)> = None;
        let keep = tier.keep_ms(limits);
        let read = each_line(&path, limits.quota, |line| {
            if let Ok(h) = serde_json::from_slice::<Head>(line) {
                let place = |c: &String| header.iter().position(|h| h == c);
                // A meaning that is not ours: nothing of it is taken.
                head = (h.v == HEALTH_V).then(|| (h.run, h.cols.iter().map(place).collect()));
                return head.is_some();
            }
            if tier == Tier::Events {
                let event = serde_json::from_slice::<Event>(line);
                return event.map(|e| all.events.push(e)).is_ok();
            }
            let Some((run, places)) = &head else {
                return false;
            };
            if tier == Tier::Raw {
                let Ok(line) = serde_json::from_slice::<RowLine>(line) else {
                    return false;
                };
                let (seq, at, up, span, cells) = line;
                if fits(at, keep) {
                    until(&mut all.known, run, at);
                    let v = moved(cells.into_iter(), places, header.len());
                    let row = Row {
                        seq,
                        at,
                        up,
                        span,
                        v,
                    };
                    rows.entry(run.clone()).or_default().insert(seq, row);
                }
                return true;
            }
            let Ok(line) = serde_json::from_slice::<AggLine>(line) else {
                return false;
            };
            let (agg, first) = agg_of(line, places, header.len());
            if !fits(agg.at, keep + QUARTER_MS) {
                return true;
            }
            let step = match tier {
                Tier::Quarters => QUARTER_MS,
                _ => MINUTE_MS,
            };
            until(&mut all.known, run, agg.at + agg.span.min(step));
            if tier == Tier::Quarters {
                all.quarters.insert(agg.at, Packed::of(&agg));
            } else if seen.insert((run.clone(), agg.at, first)) {
                merge_into(&mut all.minutes, &agg, header.len());
            }
            true
        });
        match read {
            Ok(bad) => all.bad_lines += bad,
            Err(_) => all.bad_files += 1,
        }
    }
    fill_minutes(&mut all, &rows, header.len());
    let fresh = |r: &Row| r.at + limits.raw_ms >= now;
    let runs = rows.into_iter().filter_map(|(run, rows)| {
        let rows = rows.into_values().filter(fresh);
        let rows: std::collections::VecDeque<_> = rows.map(|r| (r, true)).collect();
        (!rows.is_empty()).then_some(RunRows { run, rows })
    });
    all.runs = runs.collect();
    all.runs
        .sort_by_key(|r| r.rows.front().map_or(0, |(r, _)| r.at));
    all
}

/// A killed process left no line of its last minutes, but the rows before an
/// event: they say more than a gap.
fn fill_minutes(all: &mut Loaded, rows: &BTreeMap<String, BTreeMap<u64, Row>>, cols: usize) {
    let mut left: BTreeMap<u64, Sums> = BTreeMap::new();
    for row in rows.values().flat_map(BTreeMap::values) {
        let at = floor(row.at, MINUTE_MS);
        if !all.minutes.contains_key(&at) {
            let sums = left.entry(at).or_insert_with(|| Sums::new(cols));
            sums.add_row(row.span, &row.v);
        }
    }
    for (at, sums) in left {
        let pack = Packed::of(&sums.agg(at));
        all.minutes.insert(at, pack.clone());
        all.made.push(Delta { at, first: 0, pack });
    }
}

/// Gives each line to `take`, which says whether it was one. How many were not.
fn each_line(path: &Path, most: u64, mut take: impl FnMut(&[u8]) -> bool) -> io::Result<u64> {
    let mut file = BufReader::new(File::open(path)?.take(most));
    let (mut line, mut bad) = (Vec::new(), 0);
    loop {
        line.clear();
        if file.read_until(b'\n', &mut line)? == 0 {
            return Ok(bad);
        }
        if !line.iter().all(u8::is_ascii_whitespace) && !take(&line) {
            bad += 1;
        }
    }
}

// ---- writing ---------------------------------------------------------------------

/// What is to be written, taken out of the history: [`Batch::write`] needs
/// no lock of it. Give what comes back to [`super::History::done`].
#[derive(Debug)]
pub struct Batch {
    pub(super) place: Arc<Place>,
    pub(super) run: String,
    pub(super) header: Vec<String>,
    pub(super) limits: Limits,
    pub(super) now: u64,
    pub(super) raw: Vec<Row>,
    pub(super) raw_from: Option<u64>,
    pub(super) minutes: Vec<Delta>,
    pub(super) quarters: Vec<(u64, Packed)>,
    pub(super) events: Vec<Event>,
}

/// How writing went.
#[derive(Debug)]
pub struct Outcome {
    /// What is not on the disk.
    pub(super) left: Batch,
    pub(super) wrote: Vec<Delta>,
    /// The folder became ours only now: what it had.
    pub(super) loaded: Option<Loaded>,
    pub(super) bytes: u64,
    pub(super) trouble: Option<Trouble>,
}

impl Batch {
    /// Takes as long as the disk does: only for the writer's thread.
    pub fn write(self) -> Outcome {
        let place = self.place.clone();
        let mut inner = place.inner.lock().unwrap_or_else(PoisonError::into_inner);
        let mut loaded = None;
        if inner.lock.is_none() {
            match lock(&place.dir) {
                Ok(file) => inner.lock = Some(file),
                Err(t) => return self.outcome(t),
            }
            loaded = Some(load(&place.dir, &self.header, &self.limits, self.now));
        }
        let mut out = Outcome {
            left: self,
            wrote: Vec::new(),
            loaded,
            bytes: 0,
            trouble: None,
        };
        if let Err(t) = out.write_all(&place.dir, &mut inner.headed) {
            out.trouble = Some(t);
        }
        out
    }

    /// For a batch that could not be handed to the writer: nothing of it is
    /// written now.
    pub fn give_up(self) -> Outcome {
        self.outcome(Trouble::Late)
    }

    fn outcome(self, trouble: Trouble) -> Outcome {
        Outcome {
            left: self,
            wrote: Vec::new(),
            loaded: None,
            bytes: 0,
            trouble: Some(trouble),
        }
    }

    fn text(&self, tier: Tier) -> String {
        match tier {
            Tier::Raw => lines(self.raw.iter().map(|r| (r.seq, r.at, r.up, r.span, &r.v))),
            Tier::Minutes => lines(
                self.minutes
                    .iter()
                    .map(|d| agg_line(d.pack.agg(d.at), d.first)),
            ),
            Tier::Quarters => lines(self.quarters.iter().map(|(at, p)| agg_line(p.agg(*at), 0))),
            Tier::Events => lines(self.events.iter()),
        }
    }
}

fn lines<T: Serialize>(all: impl Iterator<Item = T>) -> String {
    let mut text = String::new();
    for line in all.filter_map(|l| serde_json::to_string(&l).ok()) {
        text.push_str(&line);
        text.push('\n');
    }
    text
}

impl Outcome {
    /// How many bytes were written, and why not all.
    pub fn result(&self) -> (u64, Option<Trouble>) {
        (self.bytes, self.trouble)
    }

    /// Each kind by itself: what was written leaves `left`.
    fn write_all(&mut self, dir: &Path, headed: &mut HashSet<String>) -> Result<(), Trouble> {
        let io = |e: io::Error| Trouble::Io(e.kind());
        let today = self.left.now / DAY_MS;
        let head = Head {
            v: HEALTH_V,
            run: self.left.run.clone(),
            cols: self.left.header.clone(),
        };
        let head = lines(std::iter::once(head));
        for tier in [Tier::Raw, Tier::Events, Tier::Minutes, Tier::Quarters] {
            let mut text = self.left.text(tier);
            if text.is_empty() {
                continue;
            }
            let name = format!("{}-{today}.jsonl", tier.name());
            let path = dir.join(&name);
            let empty = std::fs::metadata(&path).map_or(0, |m| m.len()) == 0;
            if tier != Tier::Events && (empty || !headed.contains(&name)) {
                text.insert_str(0, &head);
            }
            make_room(dir, &self.left.limits, self.left.now, &path, text.len())?;
            append(&path, &text).map_err(io)?;
            self.bytes += text.len() as u64;
            headed.insert(name);
            match tier {
                Tier::Raw => {
                    self.left.raw.clear();
                    self.left.raw_from = None;
                }
                Tier::Events => self.left.events.clear(),
                Tier::Minutes => self.wrote = std::mem::take(&mut self.left.minutes),
                Tier::Quarters => self.left.quarters.clear(),
            }
        }
        Ok(())
    }
}

/// In one write. A line that a crash cut before is ended first; what a full
/// disk cut now is taken back.
fn append(path: &Path, text: &str) -> io::Result<()> {
    let mut file = OpenOptions::new()
        .create(true)
        .read(true)
        .append(true)
        .open(path)?;
    let len = file.metadata()?.len();
    let mut cut = false;
    if len > 0 {
        file.seek(SeekFrom::End(-1))?;
        let mut last = [0];
        file.read_exact(&mut last)?;
        cut = last != *b"\n";
    }
    let text = if cut {
        format!("\n{text}")
    } else {
        text.to_string()
    };
    let done = file
        .write_all(text.as_bytes())
        .and_then(|()| file.sync_data());
    if done.is_err() {
        let _ = OpenOptions::new()
            .write(true)
            .open(path)
            .and_then(|f| f.set_len(len));
    }
    done
}

/// Drops the files that are too old, and the oldest ones while `more` bytes
/// do not fit into the quota.
fn make_room(
    dir: &Path,
    limits: &Limits,
    now: u64,
    goes_on: &Path,
    more: usize,
) -> Result<(), Trouble> {
    let size = |p: &Path| std::fs::metadata(p).map_or(0, |m| m.len());
    let mut kept = Vec::new();
    for (day, tier, path) in files(dir).map_err(|e| Trouble::Io(e.kind()))? {
        let old = (day + 1) * DAY_MS + tier.keep_ms(limits) + QUARTER_MS < now;
        // (Of a clock that was ahead: it would never be old.)
        let ahead = day > now / DAY_MS + 1;
        if !(old || ahead) || path == goes_on || std::fs::remove_file(&path).is_err() {
            kept.push(path);
        }
    }
    let mut all = kept.iter().map(|p| size(p)).sum::<u64>() + more as u64;
    for path in kept.iter().filter(|p| *p != goes_on) {
        if all <= limits.quota {
            break;
        }
        let bytes = size(path);
        if std::fs::remove_file(path).is_ok() {
            all -= bytes;
        }
    }
    if all > limits.quota {
        return Err(Trouble::Quota);
    }
    Ok(())
}
