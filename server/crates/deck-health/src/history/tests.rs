use std::fs;
use std::path::{Path, PathBuf};

use super::*;
use crate::diagnose::{chain, findings, Given, Half};
use crate::hist::Hist;
use crate::rules::GAP;
use crate::view::{State, Sure};
use crate::wire::{node_header, Ask, Fact, Group, Kind, Page, Part, Proc, ProcKind, PAGE_MAX};

/// 2026-01-31, a UTC midnight.
const START: u64 = 20_484 * DAY_MS;
const HOUR: u64 = 60 * MINUTE_MS;
const COLS: [&str; 3] = ["cpu_pm", "mem_avail_mib", "swap_in_bs"];

fn dir(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("deck-health-{name}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    dir
}

/// One process that measures, with a clock that runs as fast as we like.
struct Rig {
    h: History,
    now: u64,
    up: u64,
    seq: u64,
    every: u64,
}

impl Rig {
    fn start(dir: Option<&Path>, run: &str, now: u64) -> Rig {
        Rig::with(dir, run, now, Limits::default(), &COLS)
    }

    fn with(dir: Option<&Path>, run: &str, now: u64, limits: Limits, cols: &[&str]) -> Rig {
        let dir = dir.map(Path::to_path_buf);
        Rig {
            h: History::open(dir, run.to_string(), cols, limits, now),
            now,
            up: 0,
            seq: 0,
            every: 5000,
        }
    }

    fn row(&mut self, v: Vec<Option<i64>>) {
        self.now += self.every;
        self.up += self.every;
        self.seq += 1;
        self.h.push(Row {
            seq: self.seq,
            at: self.now,
            up: self.up,
            span: self.every,
            v,
        });
    }

    fn write(&mut self) {
        if let Some(batch) = self.h.due(self.now) {
            self.h.done(batch.write());
        }
    }

    /// Rows for so long, each with its number as a figure, and one unknown.
    fn run(&mut self, ms: u64) {
        for _ in 0..ms / self.every {
            self.row(vec![Some(self.seq as i64 + 1), Some(7), None]);
            self.write();
        }
    }

    fn stop(mut self) {
        if let Some(batch) = self.h.last_batch(self.now) {
            self.h.done(batch.write());
        }
    }

    fn event(&mut self, n: u32, ended: Option<u64>) -> Event {
        let event = Event {
            id: format!("{}/{n}", self.h.run()),
            kind: Kind::Cpu,
            began: self.now,
            peak: self.now,
            ended,
            again: 0,
            facts: vec![Fact {
                col: "cpu_pm".into(),
                value: 990,
                limit: Some(900),
            }],
            before: Some(top(self.now - 5000)),
            at_peak: Some(top(self.now)),
        };
        self.h.put_event(event.clone());
        event
    }
}

fn top(at: u64) -> Top {
    let one = |i: u32| Proc {
        kind: ProcKind::Agent,
        name: String::new(),
        pane: Some(format!("w1:p{i}")),
        session: Some(format!("00000000-0000-4000-8000-{i:012}")),
        procs: 3,
        cpu_pm: Some(420 + i64::from(i)),
        rss_kib: Some(312_456),
        rd_bs: Some(0),
        wr_bs: Some(81_920),
    };
    Top {
        at,
        span: 15_000,
        list: (0..14).map(one).collect(),
        cpu: (0..10).collect(),
        rss: (2..12).collect(),
        io: (4..14).collect(),
        seen: 240,
        hidden: 0,
    }
}

fn calls(us: &[u64]) -> Vec<Calls> {
    let mut hist = Hist::default();
    us.iter().for_each(|us| hist.add(*us));
    let one = |group, part| Calls {
        group,
        part,
        hist: hist.clone(),
        timeouts: 0,
        cancelled: 0,
        errors: 0,
        unsplit: 0,
    };
    vec![one(Group::Act, Part::Run), one(Group::State, Part::Wait)]
}

/// All pages of an ask by time, the newest first.
fn pages(h: &History, ask: Ask, now: u64) -> Vec<Page> {
    let (mut ask, mut all) = (ask, Vec::new());
    loop {
        let page = h.read(&ask, now);
        let bytes = serde_json::to_vec(&page).unwrap().len();
        let max = if ask.max == 0 { PAGE_MAX } else { ask.max };
        assert!(bytes <= max, "{bytes} of {max}");
        let next = page.next;
        all.push(page);
        match next {
            Some(next) => {
                assert!(ask.to.is_none_or(|to| next < to));
                ask.to = Some(next);
            }
            None => return all,
        }
        assert!(all.len() < 5000);
    }
}

fn between(from: u64, to: u64, step: u64) -> Ask {
    Ask {
        from: Some(from),
        to: Some(to),
        step,
        ..Ask::default()
    }
}

fn after(run: &str, seq: u64) -> Ask {
    Ask {
        run: Some(run.into()),
        after: Some(seq),
        max: 4096,
        ..Ask::default()
    }
}

/// Follows a cursor to the end; `(run, seq)` of every row.
fn follow(h: &History, mut ask: Ask, now: u64) -> Vec<(String, u64)> {
    let mut all = Vec::new();
    loop {
        let page = h.read(&ask, now);
        assert!(serde_json::to_vec(&page).unwrap().len() <= 4096);
        let run = page.of.unwrap();
        all.extend(page.rows.iter().map(|r| (run.clone(), r.seq)));
        match page.next {
            Some(next) => ask = after(&run, next),
            None => return all,
        }
    }
}

// ---- keeping ---------------------------------------------------------------------

#[test]
fn an_hour_a_day_and_a_week_are_there_and_more_than_a_week_is_not() {
    let dir = dir("week");
    let mut r = Rig::start(Some(&dir), "a", START);
    r.every = 30_000;
    r.run(9 * DAY_MS);
    let now = r.now;
    let check = |h: &History| {
        // 15 minutes as measured.
        let rows = h.rows(0, u64::MAX);
        assert_eq!(rows.len(), 31);
        // An hour and a day by the minute, all of it.
        for (long, step) in [(HOUR, MINUTE_MS), (DAY_MS, 12 * MINUTE_MS)] {
            let aggs = h.aggs(now - long, now, step, &[]);
            assert_eq!(aggs.len() as u64, long / step);
            assert_eq!(gaps_in_aggs(&aggs, step, now - long, now), [[0u64; 2]; 0]);
            assert!(aggs[1..].iter().all(|a| a.span == step));
        }
        // A week by the quarter, and the columns add up over the seam.
        let week = h.aggs(now - 7 * DAY_MS, now, QUARTER_MS, &[]);
        assert_eq!(week.len(), 7 * 96);
        assert!(week[1..].iter().all(|a| a.rows == 30));
        let all = h.aggs(now - 6 * DAY_MS, now, 6 * DAY_MS, &[]);
        let last = all.last().unwrap().v[0].unwrap();
        assert_eq!(last[1], (9 * DAY_MS / 30_000) as i64);
        // What is older is gone, and that is told.
        let page = h.read(&between(0, now, QUARTER_MS), now);
        let kept = page.kept_from.unwrap();
        assert!(kept <= now - 7 * DAY_MS && kept >= now - 7 * DAY_MS - QUARTER_MS);
        assert_eq!(week[0].v[2], None);
    };
    check(&r.h);
    let kept = r.h.aggs(0, u64::MAX, QUARTER_MS, &[]);
    r.stop();
    // Old files are gone, and a new run has the same.
    let files = disk_files(&dir);
    assert!(files.iter().all(|(name, _)| !name.contains("-20484")));
    let again = Rig::start(Some(&dir), "b", now);
    check(&again.h);
    assert_eq!(again.h.aggs(0, u64::MAX, QUARTER_MS, &[]), kept);
    let _ = fs::remove_dir_all(dir);
}

fn disk_files(dir: &Path) -> Vec<(String, u64)> {
    let mut all: Vec<_> = fs::read_dir(dir)
        .unwrap()
        .flatten()
        .map(|f| {
            let name = f.file_name().to_string_lossy().into_owned();
            (name, f.metadata().unwrap().len())
        })
        .collect();
    all.sort();
    all
}

#[test]
fn in_detail_the_rows_are_bounded_by_their_number() {
    let limits = Limits {
        raw_rows: 100,
        ..Limits::default()
    };
    let mut r = Rig::with(None, "a", START, limits, &COLS);
    r.every = 1000;
    r.run(10 * MINUTE_MS);
    assert_eq!(r.h.rows(0, u64::MAX).len(), 100);
    // By time, too, also when the clock of the machine is set back.
    let mut r = Rig::start(None, "a", START);
    r.run(10 * MINUTE_MS);
    r.now -= HOUR;
    r.run(10 * MINUTE_MS);
    let ups: Vec<u64> = r.h.rows(0, u64::MAX).iter().map(|x| x.up).collect();
    assert_eq!(ups.iter().min(), Some(&(5 * MINUTE_MS)));
}

#[test]
fn a_restart_has_all_rows_after_an_orderly_stop_and_a_visible_gap_between() {
    let dir = dir("stop");
    let mut r = Rig::start(Some(&dir), "a", START);
    r.run(20 * MINUTE_MS + 25_000);
    r.h.push_calls(calls(&[5000; 6]));
    let (now, rows) = (r.now, r.h.rows(0, u64::MAX).len());
    r.stop();
    let mut r = Rig::start(Some(&dir), "b", now + 3 * MINUTE_MS);
    assert_eq!(r.h.state(), &DiskState::default());
    let (from, to) = (now - 10 * MINUTE_MS, now + 5 * MINUTE_MS);
    assert_eq!(r.h.rows(0, now + 1).len(), rows - 36);
    r.run(2 * MINUTE_MS);
    let gaps = gaps_in_rows(&r.h.rows(from, to + 1), from, to);
    assert_eq!(gaps, [[now, now + 3 * MINUTE_MS]]);
    let aggs = r.h.aggs(from, to, MINUTE_MS, &[]);
    let gaps = gaps_in_aggs(&aggs, MINUTE_MS, from, to);
    assert_eq!(gaps.len(), 1);
    assert_eq!(gaps[0][1] - gaps[0][0], 2 * MINUTE_MS);
    let act = r.h.calls(from, to);
    assert_eq!(act[0].hist.n, 6);
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn after_a_kill_the_last_minutes_are_a_gap_but_those_before_an_event_are_not() {
    let dir = dir("kill");
    let mut r = Rig::start(Some(&dir), "a", START);
    r.run(23 * MINUTE_MS);
    drop(r);
    let r2 = Rig::start(Some(&dir), "b", START + 24 * MINUTE_MS);
    let aggs = r2.h.aggs(START, START + 23 * MINUTE_MS, MINUTE_MS, &[]);
    assert_eq!(aggs.len(), 20);
    assert!(r2.h.rows(0, u64::MAX).is_empty());
    drop(r2);

    let _ = fs::remove_dir_all(&dir);
    let mut r = Rig::start(Some(&dir), "a", START);
    r.run(23 * MINUTE_MS);
    let event = r.event(1, None);
    r.write();
    drop(r);
    let r2 = Rig::start(Some(&dir), "b", START + 24 * MINUTE_MS);
    assert_eq!(r2.h.rows(0, u64::MAX).len(), 25);
    let aggs = r2.h.aggs(START, START + 23 * MINUTE_MS + 1, MINUTE_MS, &[]);
    assert_eq!(aggs.len(), 24);
    // (Nobody saw its end.)
    let mut ended = event;
    ended.ended = Some(START + 23 * MINUTE_MS);
    ended.facts.push(Fact {
        col: GAP.into(),
        value: MINUTE_MS as i64,
        limit: None,
    });
    assert_eq!(r2.h.events(0, u64::MAX), [&ended]);
    assert!(r2.h.events(r2.now - 1000, u64::MAX).is_empty());
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn minutes_made_of_the_rows_before_an_event_count_once_over_several_restarts() {
    let dir = dir("made");
    let mut r = Rig::start(Some(&dir), "a", START + 30_000);
    r.run(MINUTE_MS);
    r.event(1, None);
    r.write();
    drop(r);
    for (i, run) in ["b", "c", "d"].into_iter().enumerate() {
        let mut r = Rig::start(Some(&dir), run, START + (3 + i as u64 * 7) * MINUTE_MS);
        r.run(6 * MINUTE_MS);
        let aggs = r.h.aggs(START, START + 2 * MINUTE_MS, MINUTE_MS, &[]);
        let rows: Vec<u32> = aggs.iter().map(|a| a.rows).collect();
        assert_eq!(rows, [5, 7], "{run}");
    }
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn columns_that_changed_with_the_version_are_found_by_their_names() {
    let dir = dir("columns");
    let mut r = Rig::start(Some(&dir), "a", START);
    r.run(20 * MINUTE_MS);
    let now = r.now;
    r.stop();
    let cols = ["new_c", "mem_avail_mib", "cpu_pm"];
    let r = Rig::with(Some(&dir), "b", now, Limits::default(), &cols);
    let rows = r.h.rows(0, u64::MAX);
    assert_eq!(rows.last().unwrap().v, [None, Some(7), Some(240)]);
    let aggs =
        r.h.aggs(START + 5 * MINUTE_MS, START + 6 * MINUTE_MS, MINUTE_MS, &[]);
    assert_eq!(
        aggs[0].v,
        [None, Some([7, 7, 7, 12]), Some([60, 71, 66, 12])]
    );
    let _ = fs::remove_dir_all(dir);
}

// ---- the files -------------------------------------------------------------------

#[test]
fn broken_lines_and_foreign_files_cost_only_themselves() {
    let dir = dir("broken");
    let mut r = Rig::start(Some(&dir), "a", START);
    r.run(20 * MINUTE_MS);
    let now = r.now;
    drop(r);
    // Cut in its last line by a crash.
    let minutes = dir.join("minutes-20484.jsonl");
    let whole = fs::read(&minutes).unwrap();
    fs::write(&minutes, &whole[..whole.len() - 9]).unwrap();
    fs::write(dir.join("quarters-20484.jsonl"), b"\xff\x00{}\n[1,2]\n").unwrap();
    fs::write(dir.join("raw-20484.jsonl"), b"[1,2,3,4,[5]]\n").unwrap();
    fs::write(dir.join("events-20484.jsonl"), b"{\"id\":3}\n").unwrap();
    fs::write(dir.join("minutes-x.jsonl"), b"keep").unwrap();
    fs::create_dir(dir.join("events-20483.jsonl")).unwrap();
    let mut r = Rig::start(Some(&dir), "b", now);
    assert_eq!((r.h.state().bad_lines, r.h.state().bad_files), (5, 1));
    assert_eq!(r.h.aggs(0, u64::MAX, MINUTE_MS, &[]).len(), 19);
    // What is written after a cut line can be read.
    r.run(6 * MINUTE_MS);
    drop(r);
    let r = Rig::start(Some(&dir), "c", now + 6 * MINUTE_MS);
    assert_eq!(r.h.aggs(0, u64::MAX, MINUTE_MS, &[]).len(), 24);
    assert_eq!(fs::read(dir.join("minutes-x.jsonl")).unwrap(), b"keep");
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn a_meaning_of_another_version_is_not_taken() {
    let dir = dir("version");
    let mut r = Rig::start(Some(&dir), "a", START);
    r.run(6 * MINUTE_MS);
    let now = r.now;
    drop(r);
    let path = dir.join("minutes-20484.jsonl");
    let text = fs::read_to_string(&path).unwrap();
    fs::write(&path, text.replacen("\"v\":1", "\"v\":2", 1)).unwrap();
    let r = Rig::start(Some(&dir), "b", now);
    assert!(r.h.aggs(0, u64::MAX, MINUTE_MS, &[]).is_empty());
    assert!(r.h.state().bad_lines > 0);
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn a_folder_that_cannot_be_written_leaves_the_memory_and_is_tried_again() {
    let base = dir("unwritable");
    fs::create_dir_all(&base).unwrap();
    // A file is where the folder should be: that holds for root, too.
    let place = base.join("node");
    fs::write(&place, "x").unwrap();
    let mut r = Rig::start(Some(&place), "a", START);
    assert!(matches!(r.h.state().trouble, Some(Trouble::Io(_))));
    r.run(12 * MINUTE_MS);
    r.event(1, None);
    r.run(MINUTE_MS);
    assert!(matches!(r.h.state().trouble, Some(Trouble::Io(_))));
    assert_eq!(r.h.aggs(0, u64::MAX, MINUTE_MS, &[]).len(), 14);
    fs::remove_file(&place).unwrap();
    r.run(6 * MINUTE_MS);
    assert_eq!(r.h.state().trouble, None);
    let now = r.now;
    drop(r);
    let r = Rig::start(Some(&place), "b", now);
    let aggs = r.h.aggs(0, u64::MAX, MINUTE_MS, &[]);
    assert!(aggs.len() >= 15 && aggs[0].rows == 11, "{}", aggs.len());
    assert_eq!(r.h.events(0, u64::MAX).len(), 1);
    let _ = fs::remove_dir_all(base);
}

#[test]
fn a_disk_that_stays_full_costs_history_and_no_memory() {
    let dir = dir("full");
    let limits = Limits {
        quota: 3000,
        minutes_ms: 30 * MINUTE_MS,
        ..Limits::default()
    };
    let mut r = Rig::with(Some(&dir), "a", START, limits, &COLS);
    r.run(3 * HOUR);
    assert_eq!(r.h.state().trouble, Some(Trouble::Quota));
    assert_eq!(r.h.new_minutes.len(), 30);
    assert!(r.h.state().lost_minutes > 50);
    let files = disk_files(&dir);
    assert!(files.iter().map(|f| f.1).sum::<u64>() <= 3000);
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn the_quota_takes_the_oldest_first() {
    let dir = dir("quota");
    let limits = Limits {
        quota: 200_000,
        ..Limits::default()
    };
    let mut r = Rig::with(Some(&dir), "a", START, limits, &COLS);
    r.every = 30_000;
    for _ in 0..6 {
        r.run(DAY_MS);
        let files = disk_files(&dir);
        assert!(files.iter().map(|f| f.1).sum::<u64>() <= 200_000);
    }
    assert_eq!(r.h.state().trouble, None);
    let names: Vec<String> = disk_files(&dir).into_iter().map(|f| f.0).collect();
    assert!(names.contains(&"minutes-20489.jsonl".to_string()));
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn a_smaller_share_makes_room_with_the_next_batch() {
    let dir = dir("share");
    let mut r = Rig::start(Some(&dir), "a", START);
    r.every = 30_000;
    r.run(DAY_MS);
    let size = || disk_files(&dir).iter().map(|f| f.1).sum::<u64>();
    assert!(size() > 50_000, "{}", size());
    r.h.set_quota(50_000);
    r.run(DAY_MS / 4);
    assert!(size() <= 50_000, "{}", size());
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn a_live_ask_for_little_goes_on_by_its_cursor() {
    let cols = node_header();
    let mut r = Rig::with(None, "a", START, Limits::default(), &cols);
    r.every = 1000;
    for i in 0..300 {
        r.row(lively(cols.len(), i));
        r.h.push_calls(busy(i));
    }
    let ask = Ask {
        max: 4 * 1024,
        ..after("a", 0)
    };
    let mut seen = Vec::new();
    let mut last = 0;
    loop {
        let page = r.h.read(
            &Ask {
                after: Some(last),
                ..ask.clone()
            },
            r.now,
        );
        assert!(serde_json::to_string(&page).unwrap().len() <= 4 * 1024);
        let Some(newest) = page.rows.iter().map(|row| row.seq).max() else {
            break;
        };
        assert!(newest > last);
        last = newest;
        seen.extend(page.rows.iter().map(|row| row.seq));
    }
    assert_eq!(seen, (1..=300).collect::<Vec<_>>());
}

#[test]
fn a_hanging_writer_holds_up_nothing_and_a_batch_given_up_comes_again() {
    let dir = dir("hang");
    let mut r = Rig::start(Some(&dir), "a", START);
    let batch = (0..100).find_map(|_| {
        r.row(vec![Some(1)]);
        r.h.due(r.now)
    });
    // It is still with the writer: no second one, and rows go on.
    for _ in 0..200 {
        r.row(vec![Some(1)]);
        assert!(r.h.due(r.now).is_none());
    }
    r.h.done(batch.unwrap().give_up());
    assert_eq!(r.h.state().trouble, Some(Trouble::Late));
    r.write();
    assert_eq!(r.h.state().trouble, None);
    let now = r.now;
    drop(r);
    let r = Rig::start(Some(&dir), "b", now);
    let aggs = r.h.aggs(0, u64::MAX, MINUTE_MS, &[]);
    assert_eq!(aggs.len(), 21 + 1 - 1);
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn two_processes_on_one_folder_do_not_mix_and_the_second_takes_over() {
    let dir = dir("two");
    let mut a = Rig::start(Some(&dir), "a", START);
    a.run(10 * MINUTE_MS);
    // An update: the new server is there before the old one ends.
    let mut b = Rig::start(Some(&dir), "b", a.now);
    assert_eq!(b.h.state().trouble, Some(Trouble::Taken));
    b.run(3 * MINUTE_MS);
    a.run(3 * MINUTE_MS);
    a.stop();
    b.run(4 * MINUTE_MS);
    assert_eq!(b.h.state().trouble, None);
    // What the old one wrote at its end is there, and nothing twice.
    let check = |h: &History| {
        let aggs = h.aggs(START, START + 17 * MINUTE_MS, MINUTE_MS, &[]);
        let rows: Vec<u32> = aggs.iter().map(|a| a.rows).collect();
        // (Both measured for three minutes.)
        let mut want = [12; 17];
        want[0] = 11;
        want[10] = 23;
        want[11..13].fill(24);
        want[13] = 13;
        assert_eq!(rows, want);
    };
    check(&b.h);
    let now = b.now;
    b.stop();
    check(&Rig::start(Some(&dir), "c", now).h);
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn what_the_old_server_leaves_is_there_seconds_after_it_ended() {
    let dir = dir("handed");
    let mut a = Rig::start(Some(&dir), "a", START);
    a.run(7 * MINUTE_MS);
    // Rows are on the disk whose minutes are not yet.
    a.event(1, None);
    a.run(MINUTE_MS);
    let mut b = Rig::start(Some(&dir), "b", a.now);
    a.stop();
    b.run(10_000);
    assert_eq!(b.h.state().trouble, None);
    assert_eq!(b.h.rows(0, START + 8 * MINUTE_MS).len(), 7 * 12 + 12 - 1);
    let aggs = b.h.aggs(START, START + 8 * MINUTE_MS, MINUTE_MS, &[]);
    let rows: Vec<u32> = aggs.iter().map(|a| a.rows).collect();
    assert_eq!(rows, [11, 12, 12, 12, 12, 12, 12, 12], "none twice");
    // What the new one measured meanwhile goes to the disk in its time.
    b.run(6 * MINUTE_MS);
    let now = b.now;
    drop(b);
    let c = Rig::start(Some(&dir), "c", now);
    let aggs = c.h.aggs(START, START + 12 * MINUTE_MS, MINUTE_MS, &[]);
    assert_eq!(aggs.iter().map(|a| a.rows).sum::<u32>(), 12 * 12 - 1);
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn a_lasting_event_is_not_written_each_time_its_peak_rises() {
    let dir = dir("event");
    let mut r = Rig::start(Some(&dir), "a", START);
    r.run(3 * MINUTE_MS);
    let mut event = r.event(1, None);
    for _ in 0..HOUR / 5000 {
        r.row(vec![Some(1)]);
        r.write();
        event.peak = r.now;
        r.h.put_event(event.clone());
    }
    event.ended = Some(r.now);
    r.h.put_event(event.clone());
    r.run(6 * MINUTE_MS);
    let text = fs::read_to_string(dir.join("events-20484.jsonl")).unwrap();
    assert!(
        (3..=6).contains(&text.lines().count()),
        "{}",
        text.lines().count()
    );
    let now = r.now;
    drop(r);
    let r = Rig::start(Some(&dir), "b", now);
    assert_eq!(r.h.events(0, u64::MAX), [&event]);
    let _ = fs::remove_dir_all(dir);
}

/// How the server is and what is found, from what a node's history has of now.
fn seen(run: &str, events: &[Event], now: u64) -> (State, Vec<(Sure, Option<u64>)>) {
    let header: Vec<String> = ["cpu_pm", "mem_avail_mib"].map(String::from).into();
    let rows = [Row {
        seq: 1,
        at: now,
        up: 5000,
        span: 5000,
        v: vec![Some(100), Some(9000)],
    }];
    let given = Given {
        now,
        node: Half {
            run,
            header: &header,
            rows: &rows,
            events,
            age_ms: Some(0),
            ..Half::default()
        },
        desk: Half::default(),
        link: Half::default(),
        brief: None,
        connected: true,
        limits: &Default::default(),
    };
    let found = findings(&given).into_iter().map(|f| (f.sure, f.ended));
    (chain(&given)[3].state, found.collect())
}

#[test]
fn what_a_killed_run_left_open_ended_with_it_and_stays_so() {
    let dir = dir("left-open");
    let mut r = Rig::start(Some(&dir), "a", START);
    r.run(3 * MINUTE_MS);
    let event = r.event(1, None);
    // It lasts, and minutes come to the files; then the process is killed.
    r.run(12 * MINUTE_MS);
    let (going, killed) = (seen("a", std::slice::from_ref(&event), r.now), r.now);
    assert_eq!(going, (State::Bad, vec![(Sure::Likely, None)]));
    drop(r);

    let now = killed + HOUR;
    let r = Rig::start(Some(&dir), "b", now);
    let events: Vec<Event> = r.h.events(0, u64::MAX).into_iter().cloned().collect();
    let end = events[0].ended.unwrap();
    assert!(end > event.peak + 5 * MINUTE_MS && end <= killed, "{end}");
    let gap = events[0].facts.last().unwrap();
    assert_eq!((&*gap.col, gap.value), (GAP, (now - end) as i64));
    let found = (State::Ok, vec![(Sure::Possible, Some(end))]);
    assert_eq!(seen("b", &events, now), found);
    // The next start tells the same.
    r.stop();
    let r = Rig::start(Some(&dir), "c", now + HOUR);
    assert_eq!(r.h.events(0, u64::MAX), [&events[0]]);
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn a_copy_that_saw_an_event_begin_does_not_take_it_for_now_after_a_restart() {
    let mut r = Rig::start(None, "a", START);
    r.run(MINUTE_MS);
    let event = r.event(1, None);
    r.run(5000);
    let mut copy = Copy::new();
    fetch(&mut copy, &r.h, r.now, (START, r.now + 1, 0), &[]);
    let mut b = Rig::start(None, "b", r.now + MINUTE_MS);
    b.run(MINUTE_MS);
    fetch(&mut copy, &b.h, b.now, (START, b.now + 1, 0), &[]);
    let events: Vec<Event> = copy.events(START, b.now).into_iter().cloned().collect();
    assert_eq!(events.len(), 1);
    let run = &copy.newest().unwrap().run;
    let found = (State::Ok, vec![(Sure::Possible, Some(event.peak))]);
    assert_eq!(seen(run, &events, b.now), found);
}

// ---- reading ---------------------------------------------------------------------

#[test]
fn a_cursor_goes_over_a_restart_without_loss_or_double() {
    let dir = dir("cursor");
    let mut r = Rig::start(Some(&dir), "a", START);
    r.run(10 * MINUTE_MS);
    let now = r.now;
    r.stop();
    let mut r = Rig::start(Some(&dir), "b", now);
    r.run(5 * MINUTE_MS);
    let now = r.now;
    let want = |a: u64, b: u64| {
        let mut all: Vec<_> = (a..=120).map(|i| ("a".to_string(), i)).collect();
        all.extend((b..=60).map(|i| ("b".to_string(), i)));
        all
    };
    let got = |run: &str, seq| follow(&r.h, after(run, seq), now);
    assert_eq!(got("a", 50), want(51, 1));
    assert_eq!(got("a", 120), want(121, 1));
    // The old run had rows that never reached the disk.
    assert_eq!(got("a", 400), want(121, 1));
    assert_eq!(got("b", 59), want(121, 60));
    assert_eq!(got("b", 60), []);
    // Unknown, or ahead of this run: all there is, or all of this run.
    assert_eq!(got("zz", 7), want(1, 1));
    assert_eq!(got("b", 61), want(121, 1));
    // The same page again is the same.
    let ask = after("a", 50);
    assert_eq!(r.h.read(&ask, now), r.h.read(&ask, now));
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn pages_by_time_have_everything_once_with_the_newest_first() {
    let dir = dir("pages");
    let mut r = Rig::start(Some(&dir), "a", START);
    r.run(10 * MINUTE_MS);
    r.stop();
    let mut r = Rig::start(Some(&dir), "b", START + 11 * MINUTE_MS);
    for i in 0..40 {
        r.row(vec![Some(i64::MAX), None, Some(i)]);
        r.event(i as u32, None);
        r.h.push_calls(calls(&[i as u64 * 1000; 9]));
        r.write();
    }
    r.h.set_top(top(r.now));
    let (from, to) = (START + 5 * MINUTE_MS, r.now + 1);
    let ask = Ask {
        max: 6000,
        ..between(from, to, 0)
    };
    let all = pages(&r.h, ask, r.now);
    assert!(all.len() > 10);
    assert!(all
        .iter()
        .all(|p| p.of.is_none() || p.rows.iter().all(|r| r.at >= from)));
    let rows: Vec<u64> = all.iter().flat_map(|p| &p.rows).map(|r| r.at).collect();
    let mut want: Vec<u64> = r.h.rows(from, to).iter().map(|r| r.at).collect();
    want.reverse();
    assert_eq!(rows, want);
    assert_eq!(all.iter().flat_map(|p| &p.events).count(), 40);
    assert!(all.iter().filter(|p| p.of.is_some()).all(|p| {
        let run = p.of.as_deref();
        run == Some(if p.rows[0].at > START + 11 * MINUTE_MS {
            "b"
        } else {
            "a"
        })
    }));
    // With the newest page only.
    assert_eq!(all.iter().filter(|p| p.top.is_some()).count(), 1);
    assert_eq!(all.iter().filter(|p| !p.calls.is_empty()).count(), 1);
    assert!(all[0].top.is_some());

    // By the step the same, whatever the page holds.
    for step in [MINUTE_MS, 7 * MINUTE_MS] {
        let small = Ask {
            max: 4096,
            ..between(from, to, step)
        };
        let mut aggs: Vec<_> = pages(&r.h, small, r.now)
            .into_iter()
            .flat_map(|p| p.aggs)
            .collect();
        aggs.reverse();
        assert_eq!(aggs, r.h.aggs(from, to, step, &[]));
        assert_eq!(aggs.iter().map(|a| a.at % step).sum::<u64>(), 0);
    }
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn a_page_has_the_columns_asked_for_and_what_is_known_is_not_sent_again() {
    let mut r = Rig::start(None, "a", START);
    r.run(3 * MINUTE_MS);
    r.h.push_calls(calls(&[1, 2]));
    r.h.set_pace(1000, Some(START + HOUR));
    r.h.set_top(top(r.now));
    let mut ask = between(START, r.now + 1, 0);
    ask.cols = ["swap_in_bs", "no_such", "cpu_pm"]
        .map(String::from)
        .to_vec();
    let page = r.h.read(&ask, r.now);
    assert_eq!(page.rows[0].v, [None, None, Some(36)]);
    assert_eq!(
        (page.every_ms, page.detail_until),
        (1000, Some(START + HOUR))
    );
    assert_eq!((page.seq, page.kept_from), (36, Some(START + 5000)));
    let about = page.about.unwrap();
    assert_eq!(about.header, COLS);
    ask.have = Some(about.hash.clone());
    ask.top_at = page.top.map(|t| t.at);
    let page = r.h.read(&ask, r.now);
    assert_eq!((page.about, page.top), (None, None));
    // By cursor the same.
    let mut news = after("a", 30);
    (news.have, news.top_at) = (ask.have.clone(), ask.top_at);
    let page = r.h.read(&news, r.now);
    assert_eq!((page.rows.len(), page.about, page.top), (6, None, None));
    // Another cap is news.
    r.h.set_about(
        Caps::from([("swap_in_bs".into(), crate::wire::Cap::Denied)]),
        BTreeMap::new(),
    );
    assert_ne!(r.h.read(&ask, r.now).about.unwrap().hash, about.hash);
    // Durations only by their name, or with everything.
    ask.step = MINUTE_MS;
    assert!(r
        .h
        .read(&ask, r.now)
        .aggs
        .iter()
        .all(|a| a.calls.is_empty()));
    ask.cols.push(CALLS.into());
    let page = r.h.read(&ask, r.now);
    assert_eq!((page.aggs[0].calls.len(), page.aggs[0].v.len()), (2, 3));
}

#[test]
fn events_that_changed_come_by_cursor_and_old_ones_without_their_processes() {
    let mut r = Rig::start(None, "a", START);
    r.run(MINUTE_MS);
    let mut event = r.event(1, None);
    let after = |seq| Ask {
        max: 0,
        ..after("a", seq)
    };
    let page = r.h.read(&after(11), r.now);
    assert_eq!((page.rows.len(), page.events.len()), (1, 1));
    r.run(5 * MINUTE_MS);
    let page = r.h.read(&after(13), r.now);
    assert!(page.events.is_empty());
    // It goes on: whoever looks at the last minute has to know, in short.
    let page = r.h.read(&between(r.now - MINUTE_MS, r.now + 1, 0), r.now);
    assert_eq!(
        (page.events.len(), page.events[0].before.is_some()),
        (1, false)
    );
    event.ended = Some(r.now - 90_000);
    r.h.put_event(event.clone());
    let page = r.h.read(&after(72), r.now);
    assert_eq!(page.events, [event.clone()]);
    // Its end became known in the last minute, though it was before.
    let page = r.h.read(&between(r.now - MINUTE_MS, r.now + 1, 0), r.now);
    assert_eq!(page.events, [event]);
}

// ---- Deck's copy -----------------------------------------------------------------

/// Asks until nothing is missing. How many pages it took, and their bytes.
fn fetch(
    copy: &mut Copy,
    h: &History,
    now: u64,
    ask: (u64, u64, u64),
    cols: &[String],
) -> (usize, usize) {
    let (mut n, mut bytes) = (0, 0);
    while let Some(ask) = copy.ask_for(ask.0, ask.1, ask.2, cols) {
        let page = h.read(&ask, now);
        let text = serde_json::to_string(&page).unwrap();
        assert!(text.len() <= PAGE_MAX);
        bytes += text.len();
        n += 1;
        assert!(n < 1000, "it never ends: {ask:?}");
        copy.take(&ask, serde_json::from_str(&text).unwrap());
    }
    (n, bytes)
}

#[test]
fn the_copy_fetches_only_what_is_missing_also_after_a_cut_and_a_restart() {
    let dir = dir("copy");
    let mut copy = Copy::new();
    let mut r = Rig::start(Some(&dir), "a", START);
    r.run(8 * MINUTE_MS);
    r.event(1, None);
    let from = START;
    let same = |copy: &Copy, r: &Rig, step| {
        let to = r.now + 1;
        if step == 0 {
            let has: Vec<Row> = copy.rows(from, to, &[]).into_iter().cloned().collect();
            let want: Vec<Row> = r.h.rows(from, to).into_iter().cloned().collect();
            assert_eq!(has, want);
        } else {
            assert_eq!(
                copy.aggs(from, to, step, &[]),
                r.h.aggs(from, to, step, &[])
            );
        }
        assert_eq!(copy.events(from, to), r.h.events(from, to));
    };
    // The step alone tells no processes; they are fetched for the one looked at.
    fetch(&mut copy, &r.h, r.now, (from, r.now + 1, MINUTE_MS), &[]);
    let ask = copy.ask_for_event("a/1").unwrap();
    copy.take(&ask, r.h.read(&ask, r.now));
    assert_eq!(copy.ask_for_event("a/1"), None);
    for step in [0, MINUTE_MS] {
        fetch(&mut copy, &r.h, r.now, (from, r.now + 1, step), &[]);
        same(&copy, &r, step);
    }
    // At once again: nothing to ask. The next row: only that.
    assert_eq!(copy.ask_for(from, r.now + 1, 0, &[]), None);
    r.run(10_000);
    let ask = copy.ask_for(from, r.now + 1, 0, &[]).unwrap();
    assert_eq!((ask.run.as_deref(), ask.after), (Some("a"), Some(96)));
    let page = r.h.read(&ask, r.now);
    assert_eq!(page.rows.len(), 2);
    copy.take(&ask, page.clone());
    copy.take(&ask, page);
    same(&copy, &r, 0);

    // The link is down for four minutes, and the server restarted in them.
    r.run(2 * MINUTE_MS);
    let now = r.now;
    r.stop();
    let mut r = Rig::start(Some(&dir), "b", now + MINUTE_MS);
    r.run(MINUTE_MS);
    let to = r.now + 1;
    let gaps = copy.gaps(from, to, 0, &[]);
    assert_eq!(gaps.len(), 1);
    assert!(gaps[0].loading);
    let (_, bytes) = fetch(&mut copy, &r.h, r.now, (from, to, 0), &[]);
    assert!(bytes < 8000, "{bytes}");
    same(&copy, &r, 0);
    let gaps = copy.gaps(from, to, 0, &[]);
    let want = Gap {
        from: now,
        to: now + MINUTE_MS,
        loading: false,
    };
    assert_eq!(gaps, [want]);
    fetch(&mut copy, &r.h, r.now, (from, to, MINUTE_MS), &[]);
    same(&copy, &r, MINUTE_MS);
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn what_the_node_no_longer_has_is_not_asked_again() {
    let mut r = Rig::start(None, "a", START);
    r.run(HOUR);
    let mut copy = Copy::new();
    let to = r.now + 1;
    fetch(&mut copy, &r.h, r.now, (START, to, 0), &[]);
    assert_eq!(copy.ask_for(START, to, 0, &[]), None);
    let gaps = copy.gaps(START, to, 0, &[]);
    assert_eq!(gaps.len(), 1);
    assert_eq!((gaps[0].from, gaps[0].loading), (START, false));
    // Nothing was ever kept.
    let empty = Rig::start(None, "b", START);
    let mut copy = Copy::new();
    let (n, _) = fetch(&mut copy, &empty.h, START, (START - HOUR, START, 0), &[]);
    assert!(n <= 2);
    assert!(!copy.gaps(START - HOUR, START, 0, &[])[0].loading);
}

#[test]
fn a_step_that_just_ended_is_not_loading_while_nothing_is_asked() {
    // It has data of its last two minutes only, and ended 2 s ago.
    let step = 5 * MINUTE_MS;
    let mut r = Rig::start(None, "a", START + 3 * MINUTE_MS - 3000);
    r.run(2 * MINUTE_MS + 5000);
    let mut copy = Copy::new();
    let period = (START - HOUR, r.now, step);
    fetch(&mut copy, &r.h, r.now, period, &[]);
    let gaps = copy.gaps(START - HOUR, r.now, step, &[]);
    assert!(
        !gaps.is_empty() && gaps.iter().all(|g| !g.loading),
        "{gaps:?}"
    );
}

#[test]
fn a_clock_that_is_a_moment_off_asks_for_nothing_again() {
    let mut r = Rig::start(None, "a", START);
    r.run(10 * MINUTE_MS);
    let mut copy = Copy::new();
    let from = START + 5 * MINUTE_MS;
    fetch(&mut copy, &r.h, r.now, (from, r.now, 0), &[]);
    assert_eq!(copy.ask_for(from - 2, r.now, 0, &[]), None);
    assert!(copy.gaps(from - 2, r.now, 0, &[]).is_empty());
    assert!(copy.ask_for(from - MINUTE_MS, r.now, 0, &[]).is_some());
}

#[test]
fn a_live_view_costs_little_and_stays_right() {
    let cols: Vec<String> = vec!["cpu_pm".into(), "mem_avail_mib".into()];
    let mut r = Rig::start(None, "a", START);
    r.run(2 * HOUR);
    r.event(1, None);
    let mut copy = Copy::new();
    for step in [0, 5 * MINUTE_MS] {
        let long = if step == 0 { 10 * MINUTE_MS } else { 2 * HOUR };
        fetch(&mut copy, &r.h, r.now, (r.now - long, r.now, step), &cols);
        let mut bytes = 0;
        for _ in 0..2 * MINUTE_MS / 5000 {
            r.run(5000);
            bytes += fetch(&mut copy, &r.h, r.now, (r.now - long, r.now, step), &cols).1;
        }
        assert!(bytes / 120 < 200, "{bytes}");
        r.run(MINUTE_MS);
        fetch(&mut copy, &r.h, r.now, (r.now - long, r.now, step), &cols);
        assert!(copy.gaps(r.now - long, r.now, step, &cols).is_empty());
        let (from, to) = (r.now - long, r.now);
        if step > 0 {
            assert_eq!(
                copy.aggs(from, to, step, &cols),
                r.h.aggs(from, to, step, &cols)
            );
        } else {
            assert_eq!(copy.rows(from, to, &cols).len(), 120);
        }
    }
}

#[test]
fn the_copy_follows_a_clock_that_is_set_back() {
    let mut r = Rig::start(None, "a", START);
    r.run(5 * MINUTE_MS);
    let mut copy = Copy::new();
    let from = START - HOUR;
    fetch(&mut copy, &r.h, r.now, (from, r.now + 1, 0), &[]);
    // Who asks hears of it only from the next page.
    let to = r.now + 30_000;
    r.now -= 10 * MINUTE_MS;
    fetch(&mut copy, &r.h, r.now, (from, to, 0), &[]);
    for _ in 0..12 {
        r.run(10_000);
        fetch(&mut copy, &r.h, r.now, (from, r.now + 1, 0), &[]);
    }
    let to = r.now + 1;
    assert_eq!(copy.rows(from, to, &[]).len(), 24);
}

#[test]
fn the_copy_is_bounded_and_does_not_ask_in_circles() {
    let mut r = Rig::with(None, "a", START, Limits::default(), &COLS);
    r.every = 15_000;
    r.run(26 * HOUR);
    let mut copy = Copy::new();
    for i in 0..10u64 {
        // More steps than a view holds, then others beside it.
        fetch(&mut copy, &r.h, r.now, (START, r.now, MINUTE_MS), &[]);
        let cols = vec!["cpu_pm".to_string(); 1 + i as usize];
        fetch(&mut copy, &r.h, r.now, (START, r.now, HOUR), &cols);
    }
    let kept = copy.aggs(START, r.now, MINUTE_MS, &[]);
    assert!((900..=930).contains(&kept.len()), "{}", kept.len());
    // Back in time it can still look.
    let (from, to) = (r.now - 20 * HOUR, r.now - 18 * HOUR);
    fetch(&mut copy, &r.h, r.now, (from, to, MINUTE_MS), &[]);
    assert_eq!(copy.aggs(from, to, MINUTE_MS, &[]).len(), 120);
}

// ---- budgets ---------------------------------------------------------------------

/// Figures that move as real ones do: large, small, seldom known.
fn lively(cols: usize, i: u64) -> Vec<Option<i64>> {
    let noise = |c: u64| (i * 2_654_435_761 + c * 40_503) >> 7;
    let one = |c: u64| match c % 7 {
        0 => Some((noise(c) % 1000) as i64),
        1 => Some((noise(c) % 60_000_000) as i64),
        2 => Some(40_000 + (noise(c) % 3000) as i64),
        3 => Some(0),
        4 => (c > 20).then_some((noise(c) % 5000) as i64),
        5 => Some((noise(c) % 90) as i64),
        _ => Some(123_456),
    };
    (0..cols as u64).map(one).collect()
}

/// `(bytes a day, history)` of a server with work: a minute has durations of
/// eight groups in three parts, and there are some events.
fn a_day(dir: &Path, every: u64) -> (u64, Rig) {
    let mut cols = node_header();
    cols.extend(["x1", "x2", "x3", "x4"]);
    let mut r = Rig::with(Some(dir), "a", START, Limits::default(), &cols);
    r.every = every;
    for i in 0..DAY_MS / every {
        r.row(lively(cols.len(), i));
        if r.now % MINUTE_MS < every {
            r.h.push_calls(busy(i));
        }
        // 24 events a day, each with its end.
        if r.now % HOUR < every {
            let mut event = r.event(i as u32, None);
            r.write();
            event.ended = Some(r.now);
            r.h.put_event(event);
        }
        r.write();
    }
    (r.h.state().written, r)
}

fn busy(i: u64) -> Vec<Calls> {
    use Group::*;
    let mut all = Vec::new();
    for (g, group) in [Pulse, Act, Open, History, State, Files, Usage, Health]
        .into_iter()
        .enumerate()
    {
        for part in [Part::Wait, Part::Run, Part::Write] {
            let mut hist = Hist::default();
            for n in 0..12u64 {
                hist.add(50 + (i * 7919 + n * 104_729 + g as u64 * 31) % 40_000);
            }
            all.push(Calls {
                group,
                part,
                hist,
                timeouts: 0,
                cancelled: 0,
                errors: 0,
                unsplit: 0,
            });
        }
    }
    all
}

#[test]
fn the_disk_and_the_way_are_within_their_budgets() {
    let dir = dir("budget");
    let mib = |b: u64| b as f64 / 1024.0 / 1024.0;
    let (day, r) = a_day(&dir, 5000);
    println!("a day at 5 s: {:.2} MiB", mib(day));
    assert!(mib(day) < 5.0, "{}", mib(day));
    r.stop();
    let _ = fs::remove_dir_all(&dir);

    // A full week in memory, and the columns of the screen.
    let cols = [node_header(), vec!["x1", "x2", "x3", "x4"]].concat();
    let mut r = Rig::with(None, "a", START, Limits::default(), &cols);
    for (every, long) in [(MINUTE_MS, 7 * DAY_MS), (5000, 20 * MINUTE_MS)] {
        r.every = every;
        for i in 0..long / every {
            r.row(lively(cols.len(), i));
            if r.now % MINUTE_MS < every {
                r.h.push_calls(busy(i));
            }
            if r.now % HOUR < every {
                r.event(i as u32, Some(r.now));
            }
        }
    }
    let cols: Vec<String> = [
        "cpu_pm",
        "mem_avail_mib",
        "swap_in_bs",
        "swap_out_bs",
        "psi_mem_pm",
        "disk_lat_us",
        "disk_queue_c",
        "net_rx_bs",
        "net_tx_bs",
        "q_bytes",
        "q_oldest_ms",
        "calls_oldest_ms",
    ]
    .map(String::from)
    .to_vec();
    for (name, long, step) in [
        ("15 min", 15 * MINUTE_MS, 0),
        ("hour", HOUR, MINUTE_MS),
        ("day", DAY_MS, 12 * MINUTE_MS),
        ("week", 7 * DAY_MS, 84 * MINUTE_MS),
    ] {
        let mut copy = Copy::new();
        let (n, bytes) = fetch(&mut copy, &r.h, r.now, (r.now - long, r.now, step), &cols);
        let some = vec!["calls".to_string()];
        let coarse = (r.now - long, r.now, step_of_calls(long));
        let (m, calls) = fetch(&mut Copy::new(), &r.h, r.now, coarse, &some);
        println!("{name}: {n} pages, {bytes} bytes; durations {m} pages, {calls} bytes");
    }
    let (day, r) = a_day(&dir, 1000);
    println!("a day at 1 s: {:.2} MiB", mib(day));
    assert!(mib(day) < 30.0, "{}", mib(day));
    r.stop();
    let _ = fs::remove_dir_all(dir);
}

fn step_of_calls(long: u64) -> u64 {
    (long / 4).max(MINUTE_MS)
}

/// By hand, alone in its process, on Linux:
/// `cargo test -p deck-health --release -- --ignored --nocapture memory`.
#[test]
#[ignore = "measures the process"]
#[cfg(target_os = "linux")]
fn memory_of_a_full_history() {
    let rss = || {
        let text = fs::read_to_string("/proc/self/status").unwrap();
        let line = text.lines().find(|l| l.starts_with("VmRSS")).unwrap();
        let kib = line.split_whitespace().nth(1).unwrap();
        kib.parse::<f64>().unwrap() / 1024.0
    };
    let cols = [node_header(), vec!["x1", "x2", "x3", "x4"]].concat();
    let before = rss();
    let mut r = Rig::with(None, "a", START, Limits::default(), &cols);
    for (every, long) in [(60_000, 7 * DAY_MS), (1000, 20 * MINUTE_MS)] {
        r.every = every;
        for i in 0..long / every {
            r.row(lively(cols.len(), i));
            if r.now % MINUTE_MS < every {
                r.h.push_calls(busy(i));
            }
            if r.now % (50 * MINUTE_MS) < every {
                r.event(i as u32, Some(r.now));
            }
        }
    }
    println!(
        "{} rows, {} minutes, {} quarters, {} events: {:.1} MiB",
        r.h.rows(0, u64::MAX).len(),
        r.h.minutes.len(),
        r.h.quarters.len(),
        r.h.events.len(),
        rss() - before
    );
    let begun = std::time::Instant::now();
    for _ in 0..100 {
        r.h.read(&between(START, r.now, 90 * MINUTE_MS), r.now);
    }
    println!("a page: {:?}", begun.elapsed() / 100);
    let begun = std::time::Instant::now();
    for i in 0..10_000 {
        r.row(lively(cols.len(), i));
    }
    println!("a row: {:?}", begun.elapsed() / 10_000);
}
