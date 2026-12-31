//! Made-up situations, from raw rows through the rules to the findings.

use super::*;
use crate::rules::feed::*;
use crate::wire::{Group, Part, Proc};

/// Both sides as they were, second after second.
struct Scene {
    node: Feed,
    desk: Feed,
    link: Feed,
    limits: Limits,
    /// Brief and its way here.
    brief: Option<(Brief, u64)>,
    connected: bool,
    route: bool,
    node_age: Option<u64>,
    shift: i64,
    error: u64,
}

type With<'a> = &'a [(&'static str, i64)];
const FINE: With = &[];
const CPU: With = &[("cpu_pm", 980), ("psi_cpu_pm", 500)];
const SWAPPING: With = &[
    ("mem_avail_mib", 300),
    ("swap_in_bs", 9 << 20),
    ("swap_out_bs", 9 << 20),
    ("psi_mem_pm", 400),
];
const SWAPPING_AND_DISK: With = &[SWAPPING[0], SWAPPING[1], SWAPPING[2], ("psi_io_pm", 700)];
const SLOW_WAY: With = &[("rtt_us", 700_000)];
const LOST: &[(&str, Option<i64>)] = &[
    ("talk_up", Some(0)),
    ("rtt_us", None),
    ("jitter_us", None),
    ("beats_missed", Some(3)),
];

impl Scene {
    /// Five quiet minutes.
    fn new() -> Self {
        let mut scene = Self {
            node: Feed::node(),
            desk: Feed::desk(),
            link: Feed::link(),
            limits: Limits::default(),
            brief: None,
            connected: true,
            route: true,
            node_age: Some(3_000),
            shift: 0,
            error: 50,
        };
        scene.go(300, FINE, FINE, FINE);
        scene
    }

    fn of(node: With, desk: With, link: With) -> Self {
        let mut scene = Self::new();
        scene.go(90, node, desk, link);
        scene
    }

    fn go(&mut self, secs: u64, node: With, desk: With, link: With) {
        self.node.go(secs, node);
        self.desk.go(secs, desk);
        self.link.go(secs, link);
    }

    /// The node's own figures have not come: only the brief.
    fn blocked(mut self, brief: Brief, since: u64) -> Self {
        self.node = Feed::node();
        self.node_age = None;
        self.brief = Some((brief, since));
        self
    }

    fn ask<T>(&self, of: impl FnOnce(&Given) -> T) -> T {
        fn half(feed: &Feed) -> Half<'_> {
            Half {
                header: &feed.header,
                rows: &feed.rows,
                events: &feed.events,
                top: feed.top.as_ref(),
                calls: &feed.calls,
                fixed: &feed.fixed,
                every_ms: feed.every,
                age_ms: Some(1_000),
                ..Half::default()
            }
        }
        of(&Given {
            now: self.desk.at + 1_000,
            node: Half {
                age_ms: self.node_age,
                shift_ms: self.shift,
                error_ms: self.error,
                route: self.route,
                ..half(&self.node)
            },
            desk: half(&self.desk),
            link: half(&self.link),
            brief: self.brief.as_ref().map(|(brief, since)| (brief, *since)),
            connected: self.connected,
            limits: &self.limits,
        })
    }

    fn findings(&self) -> Vec<Finding> {
        self.ask(findings)
    }

    fn states(&self) -> [State; 5] {
        let chain = self.ask(chain);
        let places: Vec<_> = chain.iter().map(|s| s.place).collect();
        use Place::*;
        assert_eq!(places, [Desk, Transport, Queues, Server, Window]);
        std::array::from_fn(|i| chain[i].state)
    }
}

/// Kind, side, how sure, the network's side, and what else it could be.
type Line = (Kind, Side, Sure, Option<NetSide>, Vec<Kind>);

/// Node, desk and link as they are, the findings and the five states.
type Situation<'a> = (&'a str, With<'a>, With<'a>, With<'a>, Vec<Line>, [State; 5]);

fn lines(scene: &Scene) -> Vec<Line> {
    let findings = scene.findings().into_iter();
    findings
        .map(|f| (f.kind, f.side, f.sure, f.net, f.or))
        .collect()
}

fn brief() -> Brief {
    Brief {
        age_ms: Some(2_000),
        q_oldest_ms: Some(0),
        q_bytes: Some(0),
        cpu_pm: Some(200),
        mem_avail_pm: Some(500),
        psi_mem_pm: Some(0),
        net_err: Some(0),
        net_drop: Some(0),
        span_ms: Some(15_000),
    }
}

use Kind::*;
use NetSide::{Both, Here, There};
use Side::{Desk, Link, Node};
use State::{Bad, Ok, Slow};
use Sure::{Early, Likely, Possible};
const NO_SIDE: Option<NetSide> = Some(NetSide::Unknown);

#[test]
fn each_situation_has_its_finding() {
    let table: Vec<Situation> = vec![
        ("all is well", FINE, FINE, FINE, vec![], [Ok; 5]),
        (
            "CPU there",
            CPU,
            FINE,
            FINE,
            vec![(Cpu, Node, Likely, None, vec![])],
            [Ok, Ok, Ok, Bad, Ok],
        ),
        (
            "memory with swapping",
            SWAPPING,
            FINE,
            FINE,
            vec![(Memory, Node, Likely, None, vec![])],
            [Ok, Ok, Ok, Bad, Ok],
        ),
        (
            "much memory in use, nobody waits",
            &[("mem_avail_mib", 300), ("swap_used_mib", 4_000)],
            FINE,
            FINE,
            vec![],
            [Ok; 5],
        ),
        (
            "a slow disk",
            &[("disk_lat_us", 300_000), ("disk_queue_c", 1_200)],
            FINE,
            FINE,
            vec![(DiskSlow, Node, Likely, None, vec![])],
            [Ok, Ok, Ok, Bad, Ok],
        ),
        (
            "a full disk here",
            FINE,
            &[("disk_free_mib", 100)],
            FINE,
            vec![(DiskFull, Desk, Likely, None, vec![])],
            [Bad, Ok, Ok, Ok, Ok],
        ),
        (
            "events wait, the way is good",
            &[("q_oldest_ms", 20_000), ("q_bytes", 9 << 20)],
            FINE,
            FINE,
            vec![(Queue, Node, Likely, None, vec![Ui, Handler])],
            [Ok, Ok, Bad, Ok, Ok],
        ),
        (
            "events wait, the way is slow",
            &[("q_oldest_ms", 20_000)],
            FINE,
            SLOW_WAY,
            vec![(Transport, Link, Possible, NO_SIDE, vec![Net, Queue])],
            [Ok, Bad, Bad, Ok, Ok],
        ),
        (
            "both ends wait to send",
            &[("q_oldest_ms", 20_000)],
            FINE,
            &[("out_oldest_ms", 9_000)],
            vec![(Transport, Node, Possible, NO_SIDE, vec![Net, Queue])],
            [Ok, Ok, Bad, Ok, Ok],
        ),
        (
            "the window hangs",
            FINE,
            &[("ui_lag_ms", 4_000)],
            FINE,
            vec![(Ui, Desk, Likely, None, vec![])],
            [Ok, Ok, Ok, Ok, Bad],
        ),
        (
            "the window hangs as the computer has no CPU left",
            FINE,
            &[("cpu_pm", 990), ("psi_cpu_pm", 700), ("ui_lag_ms", 900)],
            FINE,
            vec![
                (Cpu, Desk, Likely, None, vec![]),
                (Ui, Desk, Possible, None, vec![Cpu]),
            ],
            [Bad, Ok, Ok, Ok, Bad],
        ),
        (
            "only the round trip is long",
            FINE,
            FINE,
            SLOW_WAY,
            vec![(Transport, Link, Possible, NO_SIDE, vec![Net])],
            [Ok, Bad, Ok, Ok, Ok],
        ),
        (
            "errors here",
            FINE,
            FINE,
            &[("rtt_us", 700_000), ("net_err", 40)],
            vec![
                (Net, Link, Likely, Some(Here), vec![]),
                (Transport, Link, Possible, Some(Here), vec![Net]),
            ],
            [Ok, Bad, Ok, Ok, Ok],
        ),
        (
            "errors there",
            &[("net_err", 40)],
            FINE,
            SLOW_WAY,
            vec![
                (Net, Node, Likely, Some(There), vec![]),
                (Transport, Link, Possible, Some(There), vec![Net]),
            ],
            [Ok, Bad, Ok, Ok, Ok],
        ),
        (
            "errors on both sides",
            &[("net_err", 40)],
            FINE,
            &[("rtt_us", 700_000), ("net_err", 30)],
            vec![
                (Net, Node, Likely, Some(Both), vec![]),
                (Transport, Link, Possible, Some(Both), vec![Net]),
            ],
            [Ok, Bad, Ok, Ok, Ok],
        ),
        (
            "CPU there and a slow way: both",
            CPU,
            FINE,
            SLOW_WAY,
            vec![
                (Cpu, Node, Likely, None, vec![]),
                (Transport, Link, Possible, NO_SIDE, vec![Cpu, Net]),
            ],
            [Ok, Bad, Ok, Bad, Ok],
        ),
        (
            "swapping makes the disk slow too",
            SWAPPING_AND_DISK,
            FINE,
            FINE,
            vec![
                (Memory, Node, Likely, None, vec![]),
                (DiskSlow, Node, Possible, None, vec![Memory]),
            ],
            [Ok, Ok, Ok, Bad, Ok],
        ),
    ];
    for (what, node, desk, link, want, states) in table {
        let scene = Scene::of(node, desk, link);
        assert_eq!(lines(&scene), want, "{what}");
        assert_eq!(scene.states(), states, "{what}");
        assert!(scene.findings().iter().all(|f| f.ended.is_none()));
        // The same afterwards, with its end.
        let mut scene = scene;
        scene.go(120, FINE, FINE, FINE);
        let kinds = |lines: Vec<Line>| lines.into_iter().map(|l| (l.0, l.3)).collect::<Vec<_>>();
        assert_eq!(kinds(lines(&scene)), kinds(want), "{what}, afterwards");
        assert!(scene.findings().iter().all(|f| f.ended.is_some()));
        assert_eq!(scene.states(), [Ok; 5], "{what}, afterwards");
    }
}

#[test]
fn who_leads_is_told_only_when_somebody_clearly_does() {
    let lead = |list: Vec<Proc>| {
        let mut scene = Scene::new();
        scene.node.top = Some(top(scene.node.at + 30_000, list));
        scene.go(90, CPU, FINE, FINE);
        let finding = scene.findings().remove(0);
        assert_eq!(finding.kind, Cpu);
        finding.lead.and_then(|p| p.pane)
    };
    // 8 cores, 98 % of them: 7840 in all.
    assert_eq!(
        lead(vec![agent("p1", 6_000), agent("p2", 700)]),
        Some("p1".into())
    );
    assert_eq!(lead(vec![agent("p1", 4_200), agent("p2", 3_000)]), None);
    assert_eq!(lead(vec![agent("p1", 900), agent("p2", 100)]), None);
    assert_eq!(lead(vec![]), None);
}

#[test]
fn a_slow_handler_is_a_finding_and_behind_a_full_cpu_a_sign_of_it() {
    let slow = |node: With| {
        let mut scene = Scene::new();
        scene.node.calls = vec![calls(Group::Open, Part::Run, 30, 4_000)];
        scene.go(90, node, FINE, FINE);
        scene
    };
    let scene = slow(FINE);
    assert_eq!(lines(&scene), [(Handler, Node, Likely, None, vec![])]);
    assert_eq!(scene.findings()[0].facts[0].col, "run_us.open");
    assert_eq!(scene.states(), [Ok, Ok, Ok, Bad, Ok]);
    assert_eq!(
        lines(&slow(CPU)),
        [
            (Cpu, Node, Likely, None, vec![]),
            (Handler, Node, Possible, None, vec![Cpu]),
        ]
    );
}

#[test]
fn a_side_of_the_network_is_not_named_while_the_other_one_is_not_known() {
    let errors: With = &[("rtt_us", 700_000), ("net_err", 40)];
    let mut scene = Scene::of(FINE, FINE, errors);
    scene.route = false;
    let net = |scene: &Scene| {
        let all = lines(scene);
        assert_eq!(all[0].0, Net);
        (all[0].2, all[0].3)
    };
    assert_eq!(net(&scene), (Possible, NO_SIDE), "no route there");
    scene.route = true;
    scene.node_age = Some(120_000);
    assert_eq!(net(&scene), (Possible, NO_SIDE), "old figures there");
    // Here there is no counter at all.
    let mut scene = Scene::new();
    scene.link.base.remove("net_err");
    scene.go(90, &[("net_err", 40)], FINE, SLOW_WAY);
    scene.link.rows.iter_mut().for_each(|row| {
        let at = scene.link.header.iter().position(|c| c == "net_err");
        row.v[at.unwrap()] = None;
    });
    assert_eq!(net(&scene), (Possible, NO_SIDE), "none here");
}

#[test]
fn what_was_while_the_link_was_lost_is_seen_afterwards() {
    let mut scene = Scene::new();
    scene.desk.go(180, FINE);
    scene.link.go(180, LOST);
    scene.node.go(60, FINE);
    scene.node.go(60, CPU);
    scene.node.go(60, &[("q_oldest_ms", 40_000)]);

    // While it lasts: nothing green but what is known.
    let mut cut = Scene::new();
    cut.desk.go(180, FINE);
    cut.link.go(180, LOST);
    (cut.connected, cut.node_age) = (false, Some(180_000));
    assert_eq!(cut.states(), [Ok, Bad, State::Unknown, State::Unknown, Ok]);
    assert_eq!(
        lines(&cut),
        [(LinkLost, Link, Likely, None, vec![Net, Cpu])]
    );

    scene.go(120, FINE, FINE, FINE);
    let found = scene.findings();
    let kinds: Vec<_> = found.iter().map(|f| f.kind).collect();
    // That events waited for a client that was not there is part of the loss.
    assert_eq!(kinds, [LinkLost, Cpu]);
    let lost = &found[0];
    assert_eq!((lost.began, lost.ended), (T0 + 300_000, Some(T0 + 480_000)));
    assert_eq!(
        (found[1].began, found[1].ended),
        (T0 + 360_000, Some(T0 + 420_000))
    );
    assert_eq!(scene.states(), [Ok; 5]);
}

#[test]
fn a_server_that_began_anew_explains_a_lost_link() {
    let mut scene = Scene::new();
    scene.desk.go(60, FINE);
    scene.link.go(60, LOST);
    let mut again = Feed::node();
    again.at = scene.node.at + 50_000;
    again.go(10, FINE);
    scene.node.events.extend(again.events);
    let lost = scene.findings().remove(0);
    assert_eq!((lost.kind, lost.or[0]), (LinkLost, Started));
}

#[test]
fn a_lost_packet_now_and_then_is_not_why_events_wait() {
    let mut scene = Scene::new();
    let wait: With = &[("q_oldest_ms", 20_000)];
    for _ in 0..4 {
        scene.go(15, wait, FINE, &[("jitter_us", 600_000)]);
        scene.go(15, wait, FINE, FINE);
    }
    let found = scene.findings();
    let kinds: Vec<_> = found.iter().map(|f| (f.kind, f.side)).collect();
    assert_eq!(kinds, [(Queue, Node)]);
}

#[test]
fn signs_without_a_clear_cause_are_all_only_possible() {
    // Slow, events wait, and no counter knows the route: no answer.
    let mut scene = Scene::new();
    scene.route = false;
    let link: &[(&str, Option<i64>)] = &[
        ("rtt_us", Some(700_000)),
        ("out_oldest_ms", Some(6_000)),
        ("net_err", None),
        ("net_drop", None),
    ];
    scene.link.go(90, link);
    scene
        .node
        .go(90, &[("q_oldest_ms", 9_000), ("cpu_pm", 800)]);
    scene.desk.go(90, FINE);
    assert_eq!(
        lines(&scene),
        [(Transport, Link, Possible, NO_SIDE, vec![Net, Queue])]
    );
    let cols: Vec<_> = scene.findings()[0]
        .facts
        .iter()
        .filter(|f| f.limit.is_some())
        .map(|f| (f.side, f.col.clone()))
        .collect();
    assert_eq!(
        cols,
        [
            (Link, "rtt_us".to_string()),
            (Node, "q_oldest_ms".to_string()),
            (Link, "out_oldest_ms".to_string()),
        ]
    );
}

#[test]
fn old_or_missing_figures_are_unknown_and_never_fine() {
    let mut scene = Scene::of(CPU, FINE, FINE);
    scene.node_age = Some(120_000);
    assert_eq!(scene.states(), [Ok, Ok, State::Unknown, State::Unknown, Ok]);
    let cpu = scene.findings().remove(0);
    assert_eq!((cpu.sure, cpu.ended), (Possible, Some(T0 + 390_000)));
    assert_eq!(cpu.facts.last().unwrap().col, GAP);

    let nothing = Given {
        now: T0,
        node: Half::default(),
        desk: Half::default(),
        link: Half::default(),
        brief: None,
        connected: false,
        limits: &Limits::default(),
    };
    let states: Vec<_> = chain(&nothing).iter().map(|s| s.state).collect();
    assert_eq!(states[1], Bad);
    assert_eq!(states.iter().filter(|s| **s == State::Unknown).count(), 4);
    assert_eq!(findings(&nothing), []);

    // A hidden window has no figures of its own.
    let mut scene = Scene::new();
    let hidden: &[(&str, Option<i64>)] = &[("ui_lag_ms", None), ("ui_paint_ms", None)];
    scene.desk.go(5, hidden);
    assert_eq!(scene.states()[4], State::Unknown);
}

#[test]
fn little_memory_is_never_called_fine_and_alone_only_possible() {
    let scene = |swap: i64, avail: i64| {
        let mut scene = Scene::new();
        scene.node = Feed::node();
        scene.node.base.remove("psi_mem_pm");
        scene.node.fixed.insert("swap_total_mib".into(), swap);
        scene.node.watch.fixed(&scene.node.fixed);
        scene.node.go(300, FINE);
        scene.node.go(90, &[("mem_avail_mib", avail)]);
        scene.desk.go(90, FINE);
        scene.link.go(90, FINE);
        scene
    };
    // Swap would show it, and does not: nobody knows.
    let quiet = scene(8_000, 300);
    assert_eq!((quiet.states()[3], lines(&quiet)), (State::Unknown, vec![]));
    assert_eq!(scene(8_000, 9_000).states()[3], Ok);
    // Nothing could show it.
    let alone = scene(0, 300);
    assert_eq!(lines(&alone), [(Memory, Node, Possible, None, vec![])]);
    assert_eq!(alone.states()[3], Slow);
    assert_eq!(scene(0, 1_300).states()[3], State::Unknown);
    assert_eq!(scene(0, 9_000).states()[3], Ok);
}

#[test]
fn a_brief_gives_an_early_finding_while_the_rest_is_stuck() {
    let stuck = |b: Brief, since| Scene::of(FINE, FINE, SLOW_WAY).blocked(b, since);
    let queue = Brief {
        q_oldest_ms: Some(30_000),
        ..brief()
    };
    let scene = stuck(queue.clone(), 10_000);
    assert!(scene.ask(|given| given.early()));
    assert_eq!(
        lines(&scene),
        [(Transport, Link, Early, NO_SIDE, vec![Net, Queue])]
    );
    assert_eq!(scene.states(), [Ok, Bad, Slow, State::Unknown, Ok]);
    assert!(scene.findings()[0]
        .facts
        .iter()
        .any(|f| f.col == "b_q_oldest_ms" && f.side == Link && f.value == 30_000));

    let short = Brief {
        cpu_pm: Some(990),
        mem_avail_pm: Some(20),
        psi_mem_pm: Some(600),
        ..brief()
    };
    let scene = Scene::new().blocked(short, 1_000);
    let mut kinds: Vec<_> = lines(&scene).into_iter().map(|l| (l.0, l.1, l.2)).collect();
    kinds.sort_by_key(|(kind, ..)| *kind);
    assert_eq!(kinds, [(Cpu, Node, Early), (Memory, Node, Early)]);
    assert_eq!(scene.states()[3], Slow);

    // The network's side, by the brief's counters and those here.
    let errors: With = &[("rtt_us", 700_000), ("net_err", 40)];
    let there = Brief {
        net_err: Some(60),
        ..brief()
    };
    for (link, brief, side) in [
        (errors, brief(), Some(Here)),
        (SLOW_WAY, there.clone(), Some(There)),
        (errors, there, Some(Both)),
    ] {
        let scene = Scene::of(FINE, FINE, link).blocked(brief, 5_000);
        let all = lines(&scene);
        assert_eq!((all[0].0, all[0].2, all[0].3), (Net, Early, side));
        assert_eq!((all[1].0, all[1].3), (Transport, side));
    }

    // Too old, or it does not say how old: it proves nothing.
    let ageless = Brief {
        age_ms: None,
        ..queue.clone()
    };
    for (brief, since) in [(queue, 44_000), (ageless, 0)] {
        let scene = stuck(brief, since);
        assert!(!scene.ask(|given| given.early()));
        assert_eq!(scene.states()[2], State::Unknown);
        assert_eq!(
            lines(&scene),
            [(Transport, Link, Possible, NO_SIDE, vec![Net, Cpu])]
        );
    }
}

#[test]
fn an_old_server_is_unknown_and_this_side_is_still_explained() {
    let mut scene = Scene::of(FINE, CPU, FINE);
    scene.node = Feed::node();
    scene.node_age = None;
    assert_eq!(
        scene.states(),
        [Bad, Ok, State::Unknown, State::Unknown, Ok]
    );
    assert_eq!(lines(&scene), [(Cpu, Desk, Likely, None, vec![])]);
}

#[test]
fn clocks_ten_minutes_apart_are_laid_on_deck_s() {
    for ahead in [600_000_i64, -600_000] {
        let mut scene = Scene::new();
        scene.node = Feed::node();
        scene.node.at = scene.node.at.saturating_add_signed(ahead);
        scene.node.go(300, FINE);
        (scene.shift, scene.error) = (-ahead, 400);
        scene.go(90, &[("net_err", 40)], FINE, SLOW_WAY);
        let found = scene.findings();
        assert_eq!(found[0].began.abs_diff(T0 + 300_000), 0);
        assert_eq!(found[1].net, Some(There));
        // Without the offset they have nothing to do with each other.
        scene.shift = 0;
        scene.go(120, FINE, FINE, FINE);
        let transport = scene.findings().into_iter().find(|f| f.kind == Transport);
        assert_eq!(transport.unwrap().net, NO_SIDE);
    }
}

#[test]
fn an_offset_that_is_off_by_its_error_still_joins_them() {
    let mut scene = Scene::new();
    scene.node.go(90, &[("net_err", 40)]);
    scene.node.go(230, FINE);
    scene.link.go(140, FINE);
    scene.link.go(90, SLOW_WAY);
    scene.link.go(90, FINE);
    scene.desk.go(320, FINE);
    let net = |scene: &Scene| {
        let all = scene.findings().into_iter();
        all.filter(|f| f.kind == Transport).map(|f| f.net).next()
    };
    assert_eq!(net(&scene), Some(NO_SIDE));
    scene.error = 30_000;
    assert_eq!(net(&scene), Some(Some(There)));
}

#[test]
fn rows_of_a_second_give_the_same_and_a_flapping_figure_one_finding() {
    let mut scene = Scene::new();
    for feed in [&mut scene.node, &mut scene.desk, &mut scene.link] {
        feed.every = 1_000;
    }
    scene.go(90, CPU, FINE, SLOW_WAY);
    let kinds: Vec<_> = scene.findings().iter().map(|f| f.kind).collect();
    assert_eq!(kinds, [Cpu, Transport]);
    assert_eq!(scene.states(), [Ok, Bad, Ok, Bad, Ok]);

    let mut scene = Scene::new();
    for _ in 0..10 {
        scene.go(40, CPU, FINE, FINE);
        scene.go(40, FINE, FINE, FINE);
    }
    assert_eq!(lines(&scene).len(), 1);
}

#[test]
fn a_step_is_of_the_time_that_begins_with_it() {
    // Events waited from the first to the fourth minute of a step long ago, of
    // which only the steps are left. In that one the way was good, slow after it.
    let scene = Scene::new();
    let step = 300_000;
    let begin = scene.node.at - 24 * 3600 * 1000;
    let told = |slow: [bool; 2]| {
        let rtt = scene.link.header.iter().position(|c| *c == "rtt_us");
        let agg = |i: usize| {
            let mut v = vec![None; scene.link.header.len()];
            let us = if slow[i] { 1_500_000 } else { 40_000 };
            v[rtt.unwrap()] = Some([us, us, us, 20]);
            crate::wire::Agg {
                at: begin + i as u64 * step,
                span: step,
                rows: 20,
                v,
                calls: Vec::new(),
            }
        };
        let aggs = [agg(0), agg(1)];
        let event = Event {
            id: "r/1".into(),
            kind: Queue,
            began: begin + 60_000,
            peak: begin + 120_000,
            ended: Some(begin + 240_000),
            again: 0,
            facts: Vec::new(),
            before: None,
            at_peak: None,
        };
        scene.ask(|given| {
            let mut given = *given;
            given.link.aggs = &aggs;
            given.node.events = std::slice::from_ref(&event);
            findings(&given)[0].kind
        })
    };
    assert_eq!(told([false, true]), Queue);
    assert_eq!(told([true, false]), Transport);
}
