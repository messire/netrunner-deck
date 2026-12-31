use super::*;

const S: u64 = 1000 * PER_MS;
const OWN_PID: u32 = 10;
/// The boot, unix ms.
const ZERO: i64 = 1_700_000_000_000;

fn one(pid: u32, parent: u32, name: &str) -> Seen {
    Seen {
        pid,
        parent,
        start: u64::from(pid) * S,
        cpu_us: 0,
        rss_kib: 100,
        threads: 1,
        io: Some((0, 0)),
        tag: [0; 16],
        name: name.into(),
    }
}

fn look(mut list: Vec<Seen>, seconds: u64) -> Look {
    list.sort_by_key(|p| p.pid);
    Look {
        list,
        hidden: 0,
        now: seconds * S,
        zero_ms: ZERO,
    }
}

fn root(pid: u32) -> Root {
    Root {
        pid,
        // (Its process began at `pid` seconds.)
        epoch_ms: ZERO as u64 + u64::from(pid) * 1000 + 50,
        pane: format!("p-{pid}"),
        session: Some(format!("s-{pid}")),
    }
}

/// `span` in seconds.
fn sum_of(before: Option<&Look>, now: &Look, roots: &[Root]) -> Top {
    let last = before.map(|l| (l, (now.now - l.now) / 10));
    sum(last, now, roots, OWN_PID, &mut HashMap::new())
}

fn agent<'a>(top: &'a Top, pane: &str) -> &'a Proc {
    let found = top.list.iter().find(|p| p.pane.as_deref() == Some(pane));
    found.unwrap_or_else(|| panic!("{pane} in {top:?}"))
}

fn other<'a>(top: &'a Top, name: &str) -> &'a Proc {
    let found = top.list.iter().find(|p| p.name == name);
    found.unwrap_or_else(|| panic!("{name} in {top:?}"))
}

/// The server, a shell of it, two hosts (one started by the other), and
/// two processes of somebody else.
fn machine() -> Vec<Seen> {
    vec![
        one(1, 0, "init"),
        one(10, 1, "deck-server"),
        one(11, 10, "sh"),
        one(20, 11, "deck-server"),
        one(21, 20, "claude"),
        one(22, 21, "rg"),
        one(30, 22, "deck-server"),
        one(31, 30, "claude"),
        one(40, 1, "db"),
        one(41, 40, "db"),
    ]
}

#[test]
fn each_process_is_in_one_tree_and_a_root_inside_another_starts_its_own() {
    let top = sum_of(None, &look(machine(), 100), &[root(20), root(30)]);
    let count = |p: &Proc| (p.kind, p.procs, p.rss_kib);
    assert_eq!(count(&top.list[0]), (ProcKind::Own, 2, Some(200)));
    assert_eq!(count(agent(&top, "p-20")), (ProcKind::Agent, 3, Some(300)));
    assert_eq!(count(agent(&top, "p-30")), (ProcKind::Agent, 2, Some(200)));
    assert_eq!(count(other(&top, "db")), (ProcKind::Other, 2, Some(200)));
    let all: u32 = top.list.iter().map(|p| p.procs).sum();
    assert_eq!((all, top.seen, top.hidden), (10, 10, 0));
    assert_eq!(agent(&top, "p-30").session.as_deref(), Some("s-30"));
    // The first look has no rates, and nothing leads by them.
    assert!(top
        .list
        .iter()
        .all(|p| p.cpu_pm.is_none() && p.rd_bs.is_none()));
    assert!(top.cpu.is_empty() && top.io.is_empty());
}

#[test]
fn a_tree_is_as_busy_as_its_processes_together_also_above_one_core() {
    let before = look(machine(), 100);
    let mut now = machine();
    for p in &mut now {
        match p.pid {
            // Ten seconds of 15 each.
            21 | 22 => p.cpu_us = 10_000_000,
            31 => (p.cpu_us, p.io) = (1_500_000, Some((15_000, 30_000))),
            _ => {}
        }
    }
    let top = sum_of(Some(&before), &look(now, 115), &[root(20), root(30)]);
    assert_eq!(top.span, 15_000);
    assert_eq!(agent(&top, "p-20").cpu_pm, Some(1333));
    let second = agent(&top, "p-30");
    assert_eq!(
        (second.cpu_pm, second.rd_bs, second.wr_bs),
        (Some(100), Some(1000), Some(2000))
    );
    let led = |by: &[u8]| -> Vec<&str> {
        let rows = by.iter().map(|i| &top.list[usize::from(*i)]);
        rows.map(|p| p.pane.as_deref().unwrap_or("-")).collect()
    };
    assert_eq!(led(&top.cpu), ["p-20", "p-30"]);
    assert_eq!(led(&top.io), ["p-30"]);
    // Measured and idle, which is not the same as unknown.
    assert_eq!(top.list[0].cpu_pm, Some(0));
}

#[test]
fn a_pid_that_is_used_again_is_another_process() {
    let mut before = machine();
    before[8].cpu_us = 9_000_000;
    let before = look(before, 100);
    let mut now = machine();
    // It began at second 105 and counted from nothing.
    (now[8].start, now[8].cpu_us) = (105 * S, 1_000_000);
    let top = sum_of(Some(&before), &look(now.clone(), 110), &[]);
    assert_eq!(other(&top, "db").cpu_pm, Some(100));
    // One seen for the first time that was there before has no base.
    (now[8].start, now[9].start) = (90 * S, 91 * S);
    let top = sum_of(Some(&before), &look(now, 110), &[]);
    assert_eq!(other(&top, "db").cpu_pm, None);
}

#[test]
fn the_pid_of_an_epoch_is_a_host_only_if_it_began_before() {
    let mut list = machine();
    let roots = [root(20)];
    let mut hosts = HashMap::new();
    let mut agents = |list: &[Seen], zero_ms: i64| {
        let mut now = look(list.to_vec(), 500);
        now.zero_ms = zero_ms;
        let top = sum(None, &now, &roots, OWN_PID, &mut hosts);
        top.list.iter().filter(|p| p.pane.is_some()).count()
    };
    assert_eq!(agents(&list, ZERO), 1);
    // The clock was set an hour ahead: it is still the same process.
    assert_eq!(agents(&list, ZERO + 3_600_000), 1);
    // The host ended, and its pid was given to somebody else.
    list[3].start = 400 * S;
    assert_eq!(agents(&list, ZERO), 0);
    // Also when nobody saw the host itself.
    let top = sum_of(None, &look(list, 500), &roots);
    assert!(top.list.iter().all(|p| p.pane.is_none()));
}

#[test]
fn a_parent_that_began_later_is_none_and_a_circle_ends() {
    let mut list = machine();
    // Its parent's pid was given to the server.
    list[8].parent = OWN_PID;
    list[8].start = S;
    let mut a = one(50, 51, "odd");
    let mut b = one(51, 50, "odd");
    (a.start, b.start) = (50 * S, 50 * S);
    list.extend([a, b, one(60, 60, "odd")]);
    let top = sum_of(None, &look(list, 100), &[]);
    assert_eq!(other(&top, "db").procs, 2);
    assert_eq!(other(&top, "odd").procs, 3);
}

#[test]
fn io_that_may_not_be_known_is_not_told_as_none() {
    let mut before = machine();
    before[8].io = None;
    before[9].io = None;
    before[0].io = None;
    let mut now = before.clone();
    now[9].io = Some((5, 5));
    now[8].cpu_us = 100;
    let mut now = look(now, 110);
    now.hidden = 3;
    let top = sum_of(Some(&look(before, 100)), &now, &[]);
    let db = other(&top, "db");
    assert_eq!((db.rd_bs, db.wr_bs), (None, None));
    assert_eq!(top.list[0].rd_bs, Some(0));
    assert_eq!((top.seen, top.hidden), (13, 3));
}

#[test]
fn ten_lead_by_each_resource_and_a_row_stands_once() {
    let before: Vec<Seen> = (100..160)
        .map(|pid| one(pid, 1, &format!("n{pid}")))
        .chain([one(OWN_PID, 1, "deck-server")])
        .collect();
    let mut now = before.clone();
    for p in &mut now {
        let i = u64::from(p.pid);
        match p.pid {
            100..=119 => p.cpu_us = i * 1000,
            120..=139 => p.rss_kib = i * 1000,
            140..=159 => p.io = Some((i * 1000, 0)),
            _ => {}
        }
    }
    let top = sum_of(Some(&look(before, 200)), &look(now, 210), &[]);
    assert_eq!((top.cpu.len(), top.rss.len(), top.io.len()), (10, 10, 10));
    assert_eq!(top.list.len(), 31);
    let first = |by: &[u8]| top.list[usize::from(by[0])].name.as_str();
    assert_eq!(first(&top.cpu), "n119");
    assert_eq!(first(&top.rss), "n139");
    assert_eq!(first(&top.io), "n159");
    let names: HashSet<&str> = top.list.iter().map(|p| p.name.as_str()).collect();
    assert_eq!(names.len(), 31);
}

#[test]
fn what_a_process_calls_itself_is_cut_to_a_name() {
    for (word, name) in [
        ("tmux: server", "tmux"),
        ("kworker/0:1-events", "kworker"),
        ("(sd-pam)", "sd-pam"),
        ("node", "node"),
        ("", "?"),
        ("/", "?"),
    ] {
        assert_eq!(plain(word), name);
    }
}

mod pid_texts {
    use super::pid_text::*;

    #[test]
    fn stat_whatever_the_program_is_called() {
        let text = b"77 (a) S 1 (b) c) R 5 77 77 0 -1 4194560 100 0 0 0 7 3 9 9 20 0 12 0 4242 1000 33 18446744073709551615 1\n";
        let got = stat(text).unwrap();
        assert_eq!(
            (got.parent, got.cpu, got.threads, got.start, got.pages),
            (5, 10, 12, 4242, 33)
        );
        assert_eq!(word(&got.tag), "a) S 1 (b) c");
        for odd in [
            &b""[..],
            b"77 (a",
            b"77 (a) S 5",
            b"77 )a( S 1 2",
            b"x (a) S y 1 1",
        ] {
            assert_eq!(stat(odd), None);
        }
        // Cut in the middle of a letter.
        let mut tag = [b'a'; 16];
        tag[15] = 0xc3;
        assert_eq!(word(&tag), "a".repeat(15));
    }

    #[test]
    fn io_of_the_disk_not_of_all_calls() {
        let text =
            b"rchar: 9\nwchar: 9\nread_bytes: 4096\nwrite_bytes: 512\ncancelled_write_bytes: 0\n";
        assert_eq!(io(text), Some((4096, 512)));
        assert_eq!(io(b"rchar: 9\nread_bytes: 1\n"), None);
        assert_eq!(io(b""), None);
    }
}

/// Made-up answers of Windows.
mod nt_records {
    use super::nt_buffer::*;

    const BASE: u64 = 0x7000_0000;

    fn put(buf: &mut [u8], at: usize, bytes: &[u8]) {
        buf[at..at + bytes.len()].copy_from_slice(bytes);
    }

    fn record(next: u32, pid: u64, name_at: u64, name_len: u16) -> Vec<u8> {
        let mut r = vec![0u8; 256];
        put(&mut r, 0, &next.to_le_bytes());
        put(&mut r, 4, &8u32.to_le_bytes());
        put(&mut r, 32, &777u64.to_le_bytes());
        put(&mut r, 40, &30u64.to_le_bytes());
        put(&mut r, 48, &12u64.to_le_bytes());
        put(&mut r, 56, &name_len.to_le_bytes());
        put(&mut r, 64, &name_at.to_le_bytes());
        put(&mut r, 80, &pid.to_le_bytes());
        put(&mut r, 88, &4u64.to_le_bytes());
        put(&mut r, 144, &(5u64 << 20).to_le_bytes());
        put(&mut r, 232, &100u64.to_le_bytes());
        put(&mut r, 240, &200u64.to_le_bytes());
        r
    }

    fn named(buf: &[u8], r: &Record) -> String {
        let mut out = String::from("before");
        name(buf, r.name, &mut out);
        out
    }

    #[test]
    fn records_with_their_names() {
        let mut buf = record(272, 0, 0, 0);
        buf.extend([0; 16]);
        buf.extend(record(0, 1234, BASE + 528, 10));
        buf.extend("a.exe".encode_utf16().flat_map(u16::to_le_bytes));
        let got = records(&buf, BASE);
        // (The idle one is none.)
        assert_eq!(got.len(), 1);
        let r = &got[0];
        assert_eq!((r.pid, r.parent, r.start, r.cpu), (1234, 4, 777, 42));
        assert_eq!((r.rss, r.threads, r.rd, r.wr), (5 << 20, 8, 100, 200));
        assert_eq!(named(&buf, r), "a.exe");
    }

    #[test]
    fn what_points_outside_of_the_buffer_is_not_followed() {
        for (at, len) in [
            (BASE - 8, 10),
            (BASE + 250, 10),
            (u64::MAX - 1, 10),
            (BASE, 7),
            (BASE, 5000),
        ] {
            let buf = record(0, 5, at, len);
            assert_eq!(named(&buf, &records(&buf, BASE)[0]), "", "{at} {len}");
        }
        for next in [1, 255, 257, 100_000, u32::MAX] {
            assert_eq!(records(&record(next, 5, 0, 0), BASE).len(), 1, "{next}");
        }
        for cut in [0, 1, 255] {
            assert_eq!(records(&record(0, 5, 0, 0)[..cut], BASE), []);
        }
        // Two halves of a pair of units, each alone.
        let mut out = String::new();
        name(&[0x00, 0xd8, 0x41, 0x00], (0, 4), &mut out);
        assert_eq!(out, "?A");
    }
}

#[cfg(any(target_os = "linux", windows))]
#[test]
fn this_process_is_found() {
    let own = std::process::id();
    let mut procs = Procs::new();
    let top = procs.look(&[], own).unwrap();
    assert_eq!(top.list[0].kind, ProcKind::Own);
    assert!(top.list[0].rss_kib.unwrap() > 100 && top.seen > 1);
    assert!(procs.own_threads().unwrap() >= 1);
}

/// A program of its own that works or takes memory: this very test, started
/// once more. (Without a shell, so that it is the same on each system.)
#[cfg(any(target_os = "linux", windows))]
mod load {
    use std::process::{Child, Command, Stdio};
    use std::time::Duration;

    use super::*;
    use crate::collect::Collector;
    use crate::wire::MACHINE;

    const DO: &str = "DECK_HEALTH_TEST_LOAD";
    const MIB: usize = 96;

    #[test]
    fn helper_that_works_only_when_it_is_told() {
        match std::env::var(DO).as_deref() {
            Ok("cpu") => {
                let began = Instant::now();
                while began.elapsed() < Duration::from_secs(20) {
                    std::hint::spin_loop();
                }
            }
            Ok("memory") => {
                let taken = vec![7u8; MIB << 20];
                std::thread::sleep(Duration::from_secs(20));
                assert_eq!(std::hint::black_box(&taken)[MIB], 7);
            }
            _ => {}
        }
    }

    struct Load(Child);

    impl Load {
        fn new(what: &str) -> (Load, Root) {
            let test = "procs::tests::load::helper_that_works_only_when_it_is_told";
            let child = Command::new(std::env::current_exe().unwrap())
                .args([test, "--exact", "--test-threads=1"])
                .env(DO, what)
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()
                .unwrap();
            let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap();
            let root = Root {
                pid: child.id(),
                epoch_ms: now.as_millis() as u64,
                pane: what.into(),
                session: None,
            };
            (Load(child), root)
        }
    }

    impl Drop for Load {
        fn drop(&mut self) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }

    #[test]
    fn a_busy_loop_leads_the_top_and_taken_memory_is_seen() {
        let own = std::process::id();
        let mut machine = Collector::new(std::env::temp_dir());
        machine.take();
        let (_works, busy) = Load::new("cpu");
        let (_takes, big) = Load::new("memory");
        let roots = [busy, big];
        let mut procs = Procs::new();
        // (On a machine with much to do its share of a core comes late.)
        let until = Instant::now() + Duration::from_secs(15);
        loop {
            procs.look(&roots, own).unwrap();
            std::thread::sleep(Duration::from_millis(400));
            let top = procs.look(&roots, own).unwrap();
            let busy = top.list.iter().find(|p| p.pane.as_deref() == Some("cpu"));
            // (Ten other programs may well have more memory than it.)
            let list = &procs.last.as_ref().unwrap().1.list;
            let took = find(list, roots[1].pid).map_or(0, |i| list[i].rss_kib);
            let machine = machine.take().v[MACHINE.iter().position(|n| *n == "cpu_pm").unwrap()];
            let leads = busy.is_some_and(|p| p.cpu_pm > Some(200));
            let seen = leads
                && top
                    .cpu
                    .iter()
                    .any(|i| top.list[usize::from(*i)].pane.as_deref() == Some("cpu"))
                && took >= (MIB as u64) << 10;
            if seen {
                assert!(machine.unwrap() > 0);
                return;
            }
            assert!(Instant::now() < until, "{machine:?} {top:?}");
        }
    }
}

/// By hand, with many processes there: see `collect`'s.
#[test]
#[ignore = "measures"]
fn what_one_look_costs() {
    let mut procs = Procs::new();
    let mut took: Vec<u128> = Vec::new();
    let mut seen = 0;
    for _ in 0..40 {
        let began = Instant::now();
        seen = procs.look(&[], std::process::id()).map_or(0, |t| t.seen);
        took.push(began.elapsed().as_micros());
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    let first = took.remove(0);
    took.sort_unstable();
    println!(
        "one look at {seen} processes: first {first} us, then median {} us, p95 {} us",
        took[19], took[37]
    );
}
