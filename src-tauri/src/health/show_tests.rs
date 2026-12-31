use deck_health::meter::{Meter, Outcome};
use deck_health::rules::GAP;
use deck_health::view::{Place, State, Sure};
use deck_health::wire::{desk_header, Fact, Proc, ProcKind, DESK_OWN};
use serde_json::Value;

use super::*;

/// A minute that begins a quarter.
const NOW: u64 = 1_798_632_900_000;

fn names(header: &[&str]) -> Vec<String> {
    header.iter().map(|name| name.to_string()).collect()
}

/// Rows every `every` ms from `from` to `to`, by the clock they are told in.
fn rows(from: u64, to: u64, every: u64, cells: impl Fn(u64) -> Vec<Cell>) -> Vec<Row> {
    let row = |(i, at): (usize, u64)| Row {
        seq: i as u64 + 1,
        at,
        up: at - from,
        span: every,
        v: cells(at),
    };
    let times = (from + every..=to).step_by(every as usize);
    times.enumerate().map(row).collect()
}

fn told(header: &[&str], every: u64) -> Told {
    Told {
        run: "a".into(),
        header: names(header),
        age_ms: Some(1000),
        every_ms: Some(every),
        ..Told::default()
    }
}

fn input(range: u64) -> Input {
    Input {
        now: NOW,
        period: Period::of(range, NOW),
        connected: true,
        old: false,
        brief: None,
        detail_until: None,
        node: Told::default(),
        desk: Told::default(),
        link: Told::default(),
        queues: Vec::new(),
        limits: Limits::default(),
    }
}

fn find<'a>(view: &'a View, side: Side, col: &str) -> &'a Line {
    let mut lines = view.lines.iter();
    lines.find(|l| l.side == side && l.col == col).unwrap()
}

#[test]
fn a_period_has_even_steps_and_not_too_many() {
    for range in [15 * MINUTE, HOUR, 24 * HOUR, LONGEST, u64::MAX, 0] {
        for now in [NOW, NOW + 1, NOW + 14_999, NOW + 59_999] {
            let period = Period::of(range, now);
            assert!((1..=120).contains(&period.points()), "{period:?}");
            assert_eq!(period.to % period.step, 0);
            assert!(period.from < now && now < period.to, "{period:?}");
            // A link has a row in 15 s: a finer step would be all gaps.
            assert!(period.step >= 15 * SECOND);
            assert!(period.is_raw() || period.step.is_multiple_of(MINUTE));
        }
    }
    assert!(Period::of(15 * MINUTE, NOW).is_raw());
    assert!(!Period::of(HOUR, NOW).is_raw());
}

#[test]
fn rows_as_long_as_a_point_leave_no_gap_and_a_gap_is_no_zero() {
    let mut input = input(15 * MINUTE);
    input.link = told(LINK, 15 * SECOND);
    // Never in step with the points, and nothing measured for two minutes.
    let from = NOW - 16 * MINUTE + 7300;
    let lost = NOW - 6 * MINUTE..NOW - 4 * MINUTE;
    let rtt = |_| {
        let mut cells = vec![None; LINK.len()];
        put(&mut cells, "rtt_us", Some(50_000));
        cells
    };
    let mut all = rows(from, NOW, 15 * SECOND, rtt);
    all.retain(|row| !lost.contains(&row.at));
    input.link.rows = all;
    let view = view(input);
    let line = find(&view, Side::Link, "rtt_us");
    let place = |at: u64| ((at - view.from) / view.step) as usize;
    let missing = place(lost.start) + 1..place(lost.end) - 1;
    for (i, mean) in line.mean.iter().enumerate() {
        match missing.contains(&i) {
            true => assert_eq!(*mean, None, "{i}"),
            // (The last one has only begun.)
            false
                if i + 2 < line.mean.len()
                    && !(missing.start - 1..=missing.end + 1).contains(&i) =>
            {
                assert_eq!(*mean, Some(50_000), "{i}");
            }
            false => {}
        }
    }
    let other = find(&view, Side::Link, "out_oldest_ms");
    assert!(other.max.iter().chain(&other.mean).all(Option::is_none));
}

#[test]
fn a_peak_shorter_than_a_point_is_in_its_peak() {
    let mut input = input(15 * MINUTE);
    input.node = told(&["cpu_pm"], 5 * SECOND);
    let cpu = |at| vec![Some(if at == NOW - MINUTE { 900 } else { 0 })];
    input.node.rows = rows(NOW - 15 * MINUTE, NOW, 5 * SECOND, cpu);
    let view = view(input);
    let line = find(&view, Side::Node, "cpu_pm");
    let (i, max) = line
        .max
        .iter()
        .enumerate()
        .max_by_key(|(_, v)| **v)
        .unwrap();
    assert_eq!((*max, line.mean[i]), (Some(900), Some(300)));
    // A known 0 is a 0.
    assert_eq!(line.max[i - 3], Some(0));
}

#[test]
fn the_times_of_a_node_are_put_on_decks_clock() {
    for range in [15 * MINUTE, HOUR] {
        let mut input = input(range);
        // Its clock is seven minutes and a bit ahead.
        let ahead = 7 * MINUTE + 12_345;
        input.node = told(&["cpu_pm"], 5 * SECOND);
        input.node.shift_ms = -(ahead as i64);
        let peak = NOW - 10 * MINUTE;
        let cpu = |at: u64| {
            vec![Some(if at.abs_diff(peak + ahead) < 30_000 {
                900
            } else {
                100
            })]
        };
        input.node.rows = rows(NOW + ahead - 15 * MINUTE, NOW + ahead, 5 * SECOND, cpu);
        let first = (NOW + ahead - HOUR) / MINUTE * MINUTE;
        let agg = |at: u64| Agg {
            at,
            span: MINUTE,
            rows: 12,
            v: vec![Some(match at.abs_diff(peak + ahead) < MINUTE {
                true => [800, 900, 850, 12],
                false => [100, 100, 100, 12],
            })],
            calls: Vec::new(),
        };
        if !input.period.is_raw() {
            let aggs = (first..NOW + ahead).step_by(MINUTE as usize);
            input.node.aggs = aggs.map(agg).collect();
        }
        input.node.gaps = vec![[peak + ahead, peak + ahead + 5000]];
        input.node.events = vec![Event {
            id: "a/1".into(),
            kind: Kind::Cpu,
            began: peak + ahead,
            peak: peak + ahead + 1000,
            ended: Some(peak + ahead + MINUTE),
            again: 0,
            facts: vec![Fact {
                col: "cpu_pm".into(),
                value: 900,
                limit: Some(900),
            }],
            before: None,
            at_peak: None,
        }];
        let view = view(input);
        let max = &find(&view, Side::Node, "cpu_pm").max;
        let i = max.iter().position(|v| *v == Some(900)).unwrap() as u64;
        let at = view.from + i * view.step;
        assert!(at.abs_diff(peak) <= MINUTE + view.step, "{at} {peak}");
        assert_eq!(view.events[0].event.began, peak);
        assert_eq!(view.cover[0].gaps, [[peak, peak + 5000]]);
        // Every point has its step, though the steps are of another clock.
        let unknown = max.iter().filter(|v| v.is_none()).count();
        assert!(unknown <= 2, "{unknown}");
    }
}

#[test]
fn what_went_on_when_its_run_ended_does_not_go_on() {
    let mut input = input(15 * MINUTE);
    let event = |id: &str| Event {
        id: id.into(),
        kind: Kind::Cpu,
        began: NOW - 5 * MINUTE,
        peak: NOW - 4 * MINUTE,
        ended: None,
        again: 0,
        facts: Vec::new(),
        before: None,
        at_peak: None,
    };
    input.node = told(&["cpu_pm"], 5 * SECOND);
    input.node.rows = rows(NOW - MINUTE, NOW, 5 * SECOND, |_| vec![Some(990)]);
    input.node.events = vec![event("z/1"), event("a/1")];
    let view = view(input);
    let ended = |id: &str| {
        view.events
            .iter()
            .find(|e| e.event.id == id)
            .unwrap()
            .event
            .ended
    };
    assert_eq!((ended("z/1"), ended("a/1")), (Some(NOW - 4 * MINUTE), None));
    let left = view.findings.iter().find(|f| f.ended.is_some()).unwrap();
    assert_eq!(left.sure, Sure::Possible, "{left:?}");
    let gap = left.facts.iter().find(|f| f.col == GAP).unwrap();
    assert_eq!(
        gap.value,
        3 * MINUTE as i64,
        "until the run now had figures"
    );
}

#[test]
fn nothing_known_is_unknown_and_never_fine() {
    let nothing = view(input(HOUR));
    assert!(
        nothing.chain.iter().all(|s| s.state == State::Unknown),
        "{:?}",
        nothing.chain
    );
    assert_eq!(nothing.chain.len(), 5);
    assert_eq!(nothing.support, Support::Yes);
    let mut away = input(HOUR);
    away.connected = false;
    assert_eq!(view(away).support, Support::Away);
    let mut old = input(HOUR);
    old.old = true;
    assert_eq!(view(old).support, Support::Old);
}

/// A node with a busy CPU, an agent that leads, calls and a link: every part of
/// a view, for the TypeScript side.
fn filled() -> Input {
    let ahead = 40_000;
    let mut input = input(15 * MINUTE);
    let there = NOW + ahead;
    let cols = [
        "cpu_pm",
        "psi_cpu_pm",
        "mem_avail_mib",
        "swap_in_bs",
        "swap_out_bs",
        "disk_lat_us",
        "q_oldest_ms",
        "net_err",
        "net_drop",
    ];
    let busy = there - 4 * MINUTE;
    let node = |at: u64| {
        let (cpu, psi) = if at > busy { (970, 400) } else { (300, 10) };
        let cells = [cpu, psi, 6200, 0, 0, 900, 0, 0, 0];
        cells.map(Some).into()
    };
    let procs = Top {
        at: there - 5 * SECOND,
        span: 15 * SECOND,
        list: vec![
            Proc {
                kind: ProcKind::Agent,
                name: String::new(),
                pane: Some("w1:p1".into()),
                session: None,
                procs: 7,
                cpu_pm: Some(6400),
                rss_kib: Some(900_000),
                rd_bs: Some(0),
                wr_bs: None,
            },
            Proc {
                kind: ProcKind::Own,
                name: String::new(),
                pane: None,
                session: None,
                procs: 1,
                cpu_pm: Some(30),
                rss_kib: Some(60_000),
                rd_bs: Some(0),
                wr_bs: Some(200),
            },
        ],
        cpu: vec![0, 1],
        rss: vec![0, 1],
        io: vec![1],
        seen: 210,
        hidden: 0,
    };
    let meter = Meter::default();
    for us in [40_000, 55_000, 48_000, 61_000, 400_000, 52_000] {
        meter.ended(Group::Open, Outcome::Answered, us);
        meter.parts(
            Group::Open,
            &[
                (Part::Slot, 300),
                (Part::Serve, us / 4),
                (Part::Rest, us / 2),
            ],
        );
    }
    meter.ended(Group::Act, Outcome::Timeout, 10_000_000);
    let served = Meter::default();
    served.parts(
        Group::Open,
        &[(Part::Wait, 200), (Part::Run, 9000), (Part::Write, 90)],
    );
    input.brief = Brief::from_wire(&serde_json::json!([800, 0, 0, 970, 390, 0, 0, 0, 15000]))
        .map(|b| (b, 2000));
    input.detail_until = Some(NOW + MINUTE);
    input.node = Told {
        rows: rows(there - 15 * MINUTE, there, 5 * SECOND, node),
        events: vec![Event {
            id: "a/1".into(),
            kind: Kind::Cpu,
            began: busy + 5 * SECOND,
            peak: busy + MINUTE,
            ended: None,
            again: 0,
            facts: vec![Fact {
                col: "cpu_pm".into(),
                value: 970,
                limit: Some(900),
            }],
            before: None,
            at_peak: Some(procs.clone()),
        }],
        top: Some(procs),
        calls: served.take(),
        fixed: BTreeMap::from([("cores".into(), 8), ("mem_total_mib".into(), 16_000)]),
        caps: Caps::from([("psi_io_pm".into(), deck_health::wire::Cap::Unsupported)]),
        gaps: vec![[there - 12 * MINUTE, there - 11 * MINUTE]],
        shift_ms: -(ahead as i64),
        error_ms: 20,
        ..told(&cols, 5 * SECOND)
    };
    let header = desk_header();
    let desk = |_| {
        let known = |name: &&str| match *name {
            "cpu_pm" => Some(120),
            "mem_avail_mib" => Some(9000),
            "ui_lag_ms" => Some(12),
            _ => None,
        };
        header.iter().map(known).collect()
    };
    assert!(DESK_OWN.contains(&"ui_lag_ms"));
    input.desk = Told {
        rows: rows(NOW - 15 * MINUTE, NOW, 5 * SECOND, desk),
        fixed: BTreeMap::from([("mem_total_mib".into(), 32_000)]),
        ..told(&header, 5 * SECOND)
    };
    let link = |_| {
        let mut cells = vec![None; LINK.len()];
        let known = [
            ("talk_up", 1),
            ("feed_up", 1),
            ("connects", 2),
            ("rtt_us", 48_000),
            ("beats_missed", 0),
            ("out_oldest_ms", 0),
            ("b_cpu_pm", 970),
        ];
        for (name, value) in known {
            put(&mut cells, name, Some(value));
        }
        cells
    };
    input.link = Told {
        rows: rows(NOW - 15 * MINUTE, NOW, 15 * SECOND, link),
        calls: meter.take(),
        ..told(LINK, 15 * SECOND)
    };
    input.queues = vec![Queue {
        prio: 3,
        n: 1,
        bytes: 70_000,
        oldest_ms: 40,
        in_bs: None,
        out_bs: Some(9000),
    }];
    input
}

/// `src/health.test.ts` reads the same file. To write it anew after a change of
/// the shape: `DECK_WRITE_FIXTURE=1 cargo test health::show`.
#[test]
fn the_window_gets_what_its_side_expects() {
    let view = view(filled());
    let server = view
        .chain
        .iter()
        .find(|s| s.place == Place::Server)
        .unwrap();
    assert_eq!(server.state, State::Bad);
    let finding = &view.findings[0];
    assert_eq!((finding.kind, finding.side), (Kind::Cpu, Side::Node));
    assert!(finding.lead.is_some());
    let json = serde_json::to_value(&view).unwrap();
    let file = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../src/fixtures/health-view-deck.json"
    );
    if std::env::var_os("DECK_WRITE_FIXTURE").is_some() {
        std::fs::write(file, format!("{json}\n")).unwrap();
    }
    let there: Value = serde_json::from_str(&std::fs::read_to_string(file).unwrap()).unwrap();
    assert!(
        json == there,
        "the fixture is of another shape or other figures"
    );
}
