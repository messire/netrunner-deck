use super::feed::*;
use super::*;
use crate::wire::{Group, Part};

const HOT: &[(&str, i64)] = &[("cpu_pm", 980), ("psi_cpu_pm", 400)];

fn one(feed: &Feed, kind: Kind) -> &Event {
    let events = feed.of(kind);
    assert_eq!(events.len(), 1, "{:?}", feed.events);
    events[0]
}

#[test]
fn a_quiet_hour_has_only_its_start() {
    for mut feed in [Feed::node(), Feed::desk()] {
        feed.quiet(3600);
        assert_eq!(feed.events.len(), 1);
        let start = one(&feed, Kind::Started);
        assert_eq!((start.began, start.ended), (T0, Some(T0)));
        assert_eq!(start.id, "r1/1");
    }
    let mut link = Feed::link();
    link.quiet(3600);
    assert_eq!(link.events, []);
}

#[test]
fn an_event_has_its_beginning_peak_and_end_whether_rows_are_of_1_s_or_5_s() {
    for every in [1_000, 5_000] {
        let mut feed = Feed::node();
        feed.every = every;
        feed.quiet(60);
        feed.go(20, HOT);
        assert_eq!(feed.degraded(), [], "a short build");
        feed.go(20, &[("cpu_pm", 1000), ("psi_cpu_pm", 800)]);
        assert_eq!(one(&feed, Kind::Cpu).ended, None);
        feed.go(20, HOT);
        feed.quiet(60);
        let cpu = one(&feed, Kind::Cpu);
        assert_eq!(cpu.began, T0 + 60_000);
        assert_eq!(cpu.peak, T0 + 80_000 + every);
        assert_eq!(cpu.ended, Some(T0 + 120_000));
        assert_eq!(cpu.again, 0);
        let psi = &cpu.facts[0];
        assert_eq!(
            (&*psi.col, psi.value, psi.limit),
            ("psi_cpu_pm", 800, Some(100))
        );
        assert_eq!(feed.told, 3, "the start of the run, began, ended");
    }
}

#[test]
fn full_cores_nobody_waits_for_are_no_event_and_without_that_figure_they_are() {
    let mut feed = Feed::node();
    feed.go(300, &[("cpu_pm", 990), ("psi_cpu_pm", 20)]);
    assert_eq!(feed.degraded(), []);
    let mut feed = Feed::node();
    feed.go(300, &[("cpu_pm", Some(990)), ("psi_cpu_pm", None)]);
    assert_eq!(feed.degraded(), [Kind::Cpu]);
}

#[test]
fn flapping_between_the_limits_is_one_event_and_soon_after_joins_it() {
    let mut feed = Feed::node();
    feed.go(40, HOT);
    for _ in 0..20 {
        feed.go(5, &[("cpu_pm", 800), ("psi_cpu_pm", 90)]);
        feed.go(5, HOT);
    }
    assert_eq!(one(&feed, Kind::Cpu).ended, None);
    for _ in 0..3 {
        feed.quiet(40);
        assert!(one(&feed, Kind::Cpu).ended.is_some());
        feed.go(40, HOT);
    }
    let cpu = one(&feed, Kind::Cpu);
    assert_eq!((cpu.again, cpu.ended, cpu.began), (3, None, T0));
    feed.quiet(300);
    feed.go(40, HOT);
    assert_eq!(feed.of(Kind::Cpu).len(), 2, "too long after to be the same");
}

#[test]
fn what_is_not_known_neither_begins_nor_ends_and_after_long_is_no_recovery() {
    let blind: &[(&str, Option<i64>)] = &[("cpu_pm", None), ("psi_cpu_pm", None)];
    let mut feed = Feed::node();
    feed.go(300, blind);
    assert_eq!(feed.degraded(), []);
    feed.go(40, HOT);
    let known = feed.at;
    feed.go(20, blind);
    assert_eq!(one(&feed, Kind::Cpu).ended, None);
    feed.go(20, blind);
    let cpu = one(&feed, Kind::Cpu);
    assert_eq!(cpu.ended, Some(known));
    let gap = cpu.facts.last().unwrap();
    assert_eq!((&*gap.col, gap.value), (GAP, 35_000));
}

#[test]
fn a_gap_in_the_rows_closes_what_was_open_where_it_was_last_seen() {
    let mut feed = Feed::node();
    feed.go(40, HOT);
    let known = feed.at;
    feed.gap(600);
    feed.quiet(5);
    let cpu = one(&feed, Kind::Cpu);
    assert_eq!(cpu.ended, Some(known));
    assert!(cpu.facts.iter().any(|f| f.col == GAP));
    // It was not over: nor is it counted together over the gap.
    let mut feed = Feed::node();
    feed.go(20, HOT);
    feed.gap(600);
    feed.go(20, HOT);
    assert_eq!(feed.degraded(), []);
}

#[test]
fn a_computer_that_slept_or_whose_clock_was_set_starts_afresh() {
    for jump in [3_600_000_i64, -600_000] {
        let mut feed = Feed::desk();
        feed.go(40, HOT);
        let known = feed.at;
        feed.at = feed.at.saturating_add_signed(jump);
        feed.go(40, HOT);
        let cpu = feed.of(Kind::Cpu);
        assert_eq!(cpu.len(), 2);
        assert_eq!(
            (cpu[0].ended, cpu[1].began),
            (Some(known), feed.at - 40_000)
        );
    }
}

#[test]
fn much_memory_in_use_is_nothing_until_pages_go_both_ways_or_somebody_waits() {
    let full = ("mem_avail_mib", 700);
    for calm in [
        &[full, ("swap_used_mib", 6_000)][..],
        &[full, ("swap_out_bs", 9 << 20)],
        &[("swap_in_bs", 9 << 20), ("swap_out_bs", 9 << 20)],
        &[("psi_mem_pm", 500)],
    ] {
        let mut feed = Feed::node();
        feed.go(300, calm);
        assert_eq!(feed.degraded(), [], "{calm:?}");
    }
    for short in [
        &[full, ("swap_in_bs", 9 << 20), ("swap_out_bs", 9 << 20)][..],
        &[full, ("psi_mem_pm", 500)],
    ] {
        let mut feed = Feed::node();
        feed.go(30, short);
        assert_eq!(feed.degraded(), [Kind::Memory], "{short:?}");
        assert!(feed.events[1]
            .facts
            .iter()
            .any(|f| f.col == "mem_avail_mib"));
    }
}

/// Little memory (under a twentieth), and what else is known of it.
const SHORT: [(&str, Option<i64>); 2] = [("mem_avail_mib", Some(700)), ("psi_mem_pm", None)];
const NO_RATES: [(&str, Option<i64>); 2] = [("swap_in_bs", None), ("swap_out_bs", None)];

fn swap_of(mut feed: Feed, mib: i64) -> Feed {
    feed.fixed.insert("swap_total_mib".into(), mib);
    feed.watch.fixed(&feed.fixed);
    feed
}

#[test]
fn quiet_swap_does_not_clear_little_memory_when_nobody_tells_who_waits() {
    let mut feed = swap_of(Feed::node(), 8_000);
    let swapping = [
        &SHORT[..],
        &[
            ("swap_in_bs", Some(9 << 20)),
            ("swap_out_bs", Some(9 << 20)),
        ],
    ]
    .concat();
    feed.go(30, &swapping);
    let known = feed.at;
    assert_eq!(one(&feed, Kind::Memory).ended, None);
    feed.go(60, &SHORT);
    let memory = one(&feed, Kind::Memory);
    assert_eq!(memory.ended, Some(known));
    assert!(
        memory.facts.iter().any(|f| f.col == GAP),
        "it has not recovered"
    );
    // Alone it is no event there: swapping would show.
    let mut feed = swap_of(Feed::node(), 8_000);
    feed.go(600, &SHORT);
    assert_eq!(feed.degraded(), []);
    // Enough memory is enough, whatever else is not known.
    let mut feed = swap_of(Feed::node(), 8_000);
    feed.go(30, &swapping);
    feed.go(60, &[("psi_mem_pm", None)]);
    let ended = one(&feed, Kind::Memory);
    assert!(ended.ended.is_some() && ended.facts.iter().all(|f| f.col != GAP));
}

#[test]
fn where_neither_swap_nor_waiting_can_show_little_memory_alone_is_an_event() {
    let windows = [SHORT, NO_RATES].concat();
    for (mut feed, short, name) in [
        (
            swap_of(Feed::node(), 0),
            SHORT.to_vec(),
            "Linux without swap",
        ),
        (swap_of(Feed::node(), 8_000), windows.clone(), "Windows"),
        (swap_of(Feed::desk(), 8_000), windows, "Windows, Deck"),
    ] {
        feed.go(30, &short);
        assert_eq!(feed.degraded(), [], "{name}: a short time");
        feed.go(60, &short);
        assert_eq!(feed.degraded(), [Kind::Memory], "{name}");
        // Less strict than that it neither begins nor ends.
        let mut less = short.clone();
        less[0].1 = Some(1_300);
        feed.go(300, &less);
        assert_eq!(one(&feed, Kind::Memory).ended, None, "{name}");
        feed.go(60, &short[1..]);
        assert!(one(&feed, Kind::Memory).ended.is_some(), "{name}");
        feed.go(600, &less);
        assert_eq!(feed.degraded(), [Kind::Memory], "{name}");
    }
}

#[test]
fn a_first_dial_that_goes_on_is_no_lost_link_for_a_minute() {
    let mut link = Feed::link();
    link.go(45, &[("talk_up", 0)]);
    assert_eq!(link.degraded(), []);
    link.go(30, &[("talk_up", 0)]);
    assert_eq!(one(&link, Kind::LinkLost).began, T0);
    // One that was up is lost soon.
    let mut link = Feed::link();
    link.quiet(5);
    link.go(10, &[("talk_up", 0)]);
    assert_eq!(link.degraded(), [Kind::LinkLost]);
}

#[test]
fn a_disk_is_slow_by_latency_with_a_queue_or_by_those_who_wait() {
    let mut feed = Feed::node();
    feed.go(60, &[("disk_lat_us", 200_000)]);
    assert_eq!(feed.degraded(), []);
    feed.go(60, &[("disk_lat_us", 200_000), ("disk_queue_c", 900)]);
    assert_eq!(feed.degraded(), [Kind::DiskSlow]);
    let mut feed = Feed::node();
    feed.go(60, &[("psi_io_pm", 600)]);
    assert_eq!(feed.degraded(), [Kind::DiskSlow]);
    let mut feed = Feed::node();
    feed.go(5, &[("disk_free_mib", 300)]);
    assert_eq!(feed.degraded(), [Kind::DiskFull]);
}

#[test]
fn a_slow_handler_is_seen_by_its_own_group_and_its_limit() {
    let mut feed = Feed::node();
    // The counts grow all minute; the figures are of what is new in them.
    for n in 1..=6 {
        feed.calls = vec![calls(Group::State, Part::Run, n * 4, 3_000)];
        feed.go(10, NOTHING);
    }
    let slow = one(&feed, Kind::Handler);
    assert_eq!(slow.facts[0].col, "run_us.state");
    assert_eq!(slow.facts[0].limit, Some(1_000_000));
    assert_eq!(slow.ended, None);
    for n in 1..=12 {
        feed.calls = vec![calls(Group::State, Part::Run, n * 4, 5)];
        feed.go(10, NOTHING);
    }
    let slow = one(&feed, Kind::Handler);
    assert!(slow.ended.unwrap() <= T0 + 130_000, "{slow:?}");

    for (group, part, n, ms) in [
        (Group::Git, Part::Run, 9, 12_000),
        (Group::State, Part::Run, 4, 12_000),
        (Group::State, Part::Wait, 9, 100),
    ] {
        let mut feed = Feed::node();
        feed.calls = vec![calls(group, part, n, ms)];
        feed.quiet(40);
        assert_eq!(feed.degraded(), [], "{group:?} {n} of {ms}");
    }
    let mut feed = Feed::node();
    feed.go(20, &[("calls_oldest_ms", 70_000)]);
    assert_eq!(feed.degraded(), [Kind::Handler]);
}

#[test]
fn queues_and_losses_and_the_window_have_their_rules() {
    for (mut feed, with, kind) in [
        (Feed::node(), ("q_oldest_ms", 8_000), Kind::Queue),
        (Feed::node(), ("q_bytes", 8 << 20), Kind::Queue),
        (Feed::node(), ("write_blocked_ms", 4_000), Kind::Queue),
        (Feed::link(), ("out_oldest_ms", 8_000), Kind::Queue),
        (Feed::node(), ("net_err", 4), Kind::Net),
        (Feed::link(), ("net_drop", 60), Kind::Net),
        (Feed::desk(), ("ui_lag_ms", 900), Kind::Ui),
        (Feed::desk(), ("ui_paint_ms", 400), Kind::Ui),
        (Feed::link(), ("talk_up", 0), Kind::LinkLost),
        (Feed::link(), ("beats_missed", 2), Kind::LinkLost),
    ] {
        feed.quiet(5);
        feed.go(20, &[with]);
        assert_eq!(feed.degraded(), [kind], "{with:?}");
        feed.quiet(60);
        assert!(one(&feed, kind).ended.is_some(), "{with:?}");
    }
    // One long hang need not last any longer.
    let mut desk = Feed::desk();
    desk.go(5, &[("ui_lag_ms", 5_000)]);
    assert_eq!(desk.degraded(), [Kind::Ui]);
    // Drops as every network has them.
    let mut node = Feed::node();
    node.go(300, &[("net_drop", 8)]);
    assert_eq!(node.degraded(), []);
}

#[test]
fn a_round_trip_is_slow_beside_the_quiet_one_of_its_link() {
    let slow = |quiet: i64, now: i64| {
        let mut link = Feed::link();
        link.go(300, &[("rtt_us", quiet)]);
        link.go(60, &[("rtt_us", now)]);
        link.degraded()
    };
    assert_eq!(slow(10_000, 100_000), [], "ten times, and still quick");
    assert_eq!(slow(200_000, 400_000), [], "a far server is no slow one");
    assert_eq!(slow(40_000, 400_000), [Kind::Transport]);
    assert_eq!(slow(1_500_000, 1_500_000), [Kind::Transport]);

    let mut link = Feed::link();
    link.quiet(300);
    link.go(15, &[("rtt_us", 900_000), ("jitter_us", 860_000)]);
    link.go(15, &[("jitter_us", 860_000)]);
    link.quiet(60);
    assert_eq!(link.degraded(), [], "one late pulse");
    link.go(60, &[("out_blocked_ms", 4_500)]);
    assert_eq!(link.degraded(), [Kind::Transport]);

    let mut link = Feed::link();
    link.calls = vec![
        calls(Group::Open, Part::Rest, 10, 1_500),
        calls(Group::Open, Part::Credit, 10, 1_000),
    ];
    link.quiet(60);
    assert_eq!(one(&link, Kind::Transport).facts[0].col, WAY);
    assert_eq!(one(&link, Kind::Transport).facts[0].value, 2_500_000);
}

#[test]
fn a_link_that_came_back_and_many_new_agents_are_told_once() {
    let mut link = Feed::link();
    link.quiet(30);
    link.go(20, &[("talk_up", 0)]);
    link.base.insert("connects", 2);
    link.quiet(60);
    assert_eq!(one(&link, Kind::Reconnected).facts[0].value, 2);
    link.base.insert("connects", 3);
    link.quiet(60);
    assert_eq!(link.of(Kind::Reconnected).len(), 2, "between two rows");

    let mut node = Feed::node();
    node.quiet(60);
    node.base.insert("agents_active", 12);
    node.quiet(120);
    assert_eq!(one(&node, Kind::Agents).began, T0 + 65_000);
}

#[test]
fn the_top_before_and_at_the_peak_are_kept() {
    let mut feed = Feed::node();
    feed.top = Some(top(T0 + 55_000, vec![agent("p1", 100)]));
    feed.quiet(60);
    feed.go(35, HOT);
    // The one of that time comes when it is over.
    feed.top = Some(top(T0 + 70_000, vec![agent("p2", 7_000)]));
    feed.go(5, HOT);
    let cpu = one(&feed, Kind::Cpu);
    assert_eq!(cpu.before.as_ref().unwrap().at, T0 + 55_000);
    assert_eq!(cpu.at_peak.as_ref().unwrap().at, T0 + 70_000);
}

#[test]
fn a_rule_can_be_given_other_limits() {
    let limits = serde_json::json!({"cpu_pm": {"over": 500, "back": 400}, "psi_cpu_pm": {"over": 5, "back": 1}});
    let mut feed = Feed::node();
    feed.watch = Watch::new("r1", serde_json::from_value(limits).unwrap());
    feed.go(60, &[("cpu_pm", 600)]);
    assert_eq!(feed.degraded(), [Kind::Cpu]);
}

#[test]
fn what_is_kept_does_not_grow_with_time() {
    let mut feed = Feed::node();
    feed.every = 1_000;
    for hour in 0..3 {
        for i in 0..240_u64 {
            feed.top = Some(top(feed.at, vec![agent("p1", 100)]));
            feed.calls = vec![calls(Group::State, Part::Run, (i % 4) as u32, 30)];
            feed.go(15, if i % 40 < 4 { HOT } else { NOTHING });
        }
        let watch = &feed.watch;
        assert!(watch.tops.len() <= TOPS && watch.agents.len() <= 61);
        assert!(watch.past.kept() < 80, "hour {hour}: {}", watch.past.kept());
    }
}
