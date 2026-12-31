use super::*;

const S5: Duration = Duration::from_secs(5);

fn at(row: &Filled, name: &str) -> Cell {
    let mut names = MACHINE.iter().chain(SELF);
    row.v[names.position(|n| *n == name).unwrap()]
}

fn disk(id: &str, busy_ms: u64, ops: u64) -> Disk {
    Disk {
        id: id.into(),
        ops,
        op_us: ops * 2000,
        queue_us: ops * 3000,
        busy_us: busy_ms * 1000,
        rd: ops * 4096,
        wr: ops * 512,
    }
}

fn net(id: &str, bytes: u64, err: u64) -> Net {
    Net {
        id: id.into(),
        rx: bytes,
        tx: bytes / 2,
        err,
        drop: err * 2,
    }
}

fn nets(all: Vec<Net>, route: Option<&str>) -> Got<Nets> {
    let route = route.map(str::to_string);
    Ok(Nets { all, route })
}

fn look() -> Look {
    Look {
        cpu: Ok(Cpu {
            cores: 4,
            busy: 1000,
            iowait: Some(100),
            total: 10_000,
        }),
        load_c: Ok(52),
        mem: Ok(Room {
            total: 8 << 30,
            part: 2 << 30,
        }),
        swap: Ok(Room { total: 0, part: 0 }),
        swapped: Ok((0, 0)),
        psi: [Ok(0), Ok(1_000_000), Ok(0)],
        disks: Ok(vec![disk("a", 1000, 100), disk("b", 1000, 100)]),
        nets: nets(vec![net("one", 1000, 0), net("two", 1000, 0)], None),
        own_cpu_us: Ok(0),
        own_rss_kib: Ok(2048),
        own_threads: Ok(7),
        own_wr: Ok(0),
    }
}

#[test]
fn the_first_look_has_what_needs_no_other_and_no_rate() {
    let row = fill(None, &look(), Some(Ok((5, 10))));
    assert_eq!(row.v.len(), MACHINE.len() + SELF.len());
    assert_eq!(row.caps, []);
    let known: Vec<&str> = MACHINE
        .iter()
        .chain(SELF)
        .zip(&row.v)
        .filter_map(|(name, cell)| cell.map(|_| *name))
        .collect();
    assert_eq!(
        known,
        [
            "load_c",
            "mem_avail_mib",
            "swap_used_mib",
            "disk_free_mib",
            "own_rss_kib",
            "own_threads"
        ]
    );
}

#[test]
fn rates_are_per_second_of_the_time_between_the_looks() {
    let (before, mut now) = (look(), look());
    now.cpu = Ok(Cpu {
        cores: 4,
        busy: 1500,
        iowait: Some(300),
        total: 12_000,
    });
    now.swapped = Ok((4096 * 50, 0));
    now.psi[1] = Ok(1_500_000);
    now.disks = Ok(vec![disk("a", 1500, 110), disk("b", 3500, 600)]);
    now.nets = nets(vec![net("one", 11_000, 3), net("two", 1000, 0)], None);
    now.own_cpu_us = Ok(250_000);
    now.own_wr = Ok(5000);
    let row = fill(Some((&before, S5)), &now, None);
    for (name, cell) in [
        ("cpu_pm", 250),
        ("iowait_pm", 100),
        ("swap_in_bs", 40_960),
        ("swap_out_bs", 0),
        ("psi_mem_pm", 0),
        ("psi_io_pm", 100),
        // Of `b`, which was the busier one.
        ("disk_lat_us", 2000),
        ("disk_queue_c", 30),
        ("disk_busy_pm", 500),
        ("disk_rd_bs", 409_600),
        ("disk_wr_bs", 51_200),
        ("net_rx_bs", 2000),
        ("net_tx_bs", 1000),
        ("net_err", 3),
        ("net_drop", 6),
        ("own_cpu_pm", 50),
        ("own_wr_bs", 1000),
    ] {
        assert_eq!(at(&row, name), Some(cell), "{name}");
    }
}

#[test]
fn a_counter_that_went_back_is_no_rate_and_no_fault() {
    let mut before = look();
    before.cpu = Ok(Cpu {
        cores: 4,
        busy: 2000,
        iowait: Some(50),
        total: 9000,
    });
    before.psi[1] = Ok(2_000_000);
    before.own_cpu_us = Ok(9);
    before.nets = nets(vec![net("one", 2000, 0)], None);
    before.disks = Ok(vec![disk("a", 2000, 10), disk("b", 0, 0)]);
    let row = fill(Some((&before, S5)), &look(), None);
    for name in [
        "cpu_pm",
        "psi_io_pm",
        "own_cpu_pm",
        "net_rx_bs",
        "net_err",
        "disk_busy_pm",
    ] {
        assert_eq!(at(&row, name), None, "{name}");
    }
    assert_eq!(at(&row, "iowait_pm"), Some(50));
    assert_eq!(at(&row, "psi_mem_pm"), Some(0));
    assert_eq!(row.caps, []);
}

#[test]
fn an_idle_disk_has_no_latency_and_a_new_one_leaves_the_busiest_unknown() {
    let row = fill(Some((&look(), S5)), &look(), None);
    assert_eq!(at(&row, "disk_busy_pm"), Some(0));
    assert_eq!(at(&row, "disk_rd_bs"), Some(0));
    assert_eq!(at(&row, "disk_lat_us"), None);
    let mut now = look();
    now.disks = Ok(vec![disk("a", 1500, 110), disk("c", 9000, 900)]);
    let row = fill(Some((&look(), S5)), &now, None);
    assert_eq!(at(&row, "disk_busy_pm"), None);
    // One that was taken out leaves the others as they are.
    now.disks = Ok(vec![disk("a", 1500, 110)]);
    let row = fill(Some((&look(), S5)), &now, None);
    assert_eq!(at(&row, "disk_busy_pm"), Some(100));
}

#[test]
fn the_route_s_interface_counts_alone_and_never_against_another_one() {
    let before = look();
    let mut now = look();
    let all = vec![net("one", 6000, 5), net("two", 500_000, 90)];
    now.nets = nets(all, Some("one"));
    let row = fill(Some((&before, S5)), &now, None);
    assert_eq!(at(&row, "net_rx_bs"), Some(1000));
    assert_eq!(at(&row, "net_err"), Some(5));
    // The route goes another way now, by one that was not there before.
    now.nets = nets(vec![net("one", 6000, 5), net("new", 9, 9)], Some("new"));
    let row = fill(Some((&before, S5)), &now, None);
    assert_eq!((at(&row, "net_rx_bs"), at(&row, "net_err")), (None, None));
    // Without a route: those that were there both times.
    now.nets = nets(vec![net("one", 6000, 5), net("new", 9, 9)], None);
    let row = fill(Some((&before, S5)), &now, None);
    assert_eq!(at(&row, "net_err"), Some(5));
}

#[test]
fn what_cannot_be_read_is_empty_and_says_why() {
    let mut now = Look::none(Cap::Unsupported);
    now.disks = Err(Cap::Denied);
    now.own_wr = Err(Cap::Failed);
    let row = fill(Some((&look(), S5)), &now, Some(Err(Cap::Failed)));
    assert!(row.v.iter().all(Option::is_none));
    assert_eq!(row.caps.len(), row.v.len());
    let why = |name| row.caps.iter().find(|(n, _)| *n == name).unwrap().1;
    assert_eq!(why("cpu_pm"), Cap::Unsupported);
    assert_eq!(why("disk_lat_us"), Cap::Denied);
    assert_eq!(why("own_wr_bs"), Cap::Failed);
    // It can be read again: there is no base yet, and that is no fault.
    let row = fill(Some((&now, S5)), &look(), None);
    assert_eq!((at(&row, "cpu_pm"), row.caps.len()), (None, 0));
}

#[test]
fn an_error_says_whether_it_is_missing_or_forbidden() {
    for (kind, cap) in [
        (io::ErrorKind::NotFound, Cap::Unsupported),
        (io::ErrorKind::PermissionDenied, Cap::Denied),
        (io::ErrorKind::TimedOut, Cap::Failed),
    ] {
        assert_eq!(cap_of(&kind.into()), cap);
    }
}

#[test]
fn room_on_the_disk_that_nobody_looks_at_any_more_is_not_told() {
    let collector = Collector::new(std::env::temp_dir().join("deck-not-made-yet"));
    let space = collector.space();
    assert_eq!(space.known(Instant::now()), None);
    assert!(!collector.fixed().contains_key("disk_total_mib"));
    space.look();
    if cfg!(any(target_os = "linux", windows)) {
        let (free, total) = space.known(Instant::now()).unwrap().unwrap();
        assert!(free <= total && total > 0);
        assert_eq!(collector.fixed()["disk_total_mib"], total);
    }
    let later = Instant::now() + SPACE_OLD + S5;
    assert_eq!(space.known(later), Some(Err(Cap::Failed)));
}

#[test]
fn an_address_is_answered_by_the_route_and_nonsense_by_nothing() {
    let here: IpAddr = "127.0.0.1".parse().unwrap();
    assert_eq!(address_towards("127.0.0.1"), Some(here));
    assert_eq!(address_towards(""), None);
}

#[test]
fn faults_are_only_taken_from_the_same_interface_that_goes_on_counting() {
    let of = |id: &str, err, drop| Faults {
        id: id.into(),
        err,
        drop,
    };
    let before = of("a", 5, 7);
    assert_eq!(of("a", 6, 7).since(&before), Some((1, 0)));
    assert_eq!(of("a", 6, 1).since(&before), None);
    assert_eq!(of("b", 6, 8).since(&before), None);
    assert_eq!(Faults::of("127.0.0.1".parse().unwrap()), None);
    assert_eq!(Faults::of("192.0.2.1".parse().unwrap()), None);
}

#[cfg(any(target_os = "linux", windows))]
#[test]
fn this_machine_is_told_in_the_order_of_the_header() {
    let mut collector = Collector::new(std::env::temp_dir());
    collector.route(Some("127.0.0.1".parse().unwrap()));
    let first = collector.take();
    assert_eq!((first.v.len(), first.span_ms), (COLUMNS, 0));
    std::thread::sleep(Duration::from_millis(120));
    let row = collector.take();
    assert!(row.span_ms >= 100, "{}", row.span_ms);
    let cell = |name: &str| {
        let mut names = MACHINE.iter().chain(SELF);
        row.v[names.position(|n| *n == name).unwrap()]
    };
    let caps = collector.caps();
    assert!((0..=1000).contains(&cell("cpu_pm").unwrap()));
    assert!(cell("mem_avail_mib").unwrap() > 0);
    assert!(cell("own_rss_kib").unwrap() > 100);
    assert!(cell("own_cpu_pm").unwrap() >= 0);
    assert!(collector.route_known());
    assert_eq!(cell("net_err"), Some(0));
    let fixed = collector.fixed();
    assert!(fixed["cores"] > 0 && fixed["mem_total_mib"] >= cell("mem_avail_mib").unwrap());
    if cfg!(windows) {
        assert_eq!(caps["load_c"], Cap::Unsupported);
        collector.threads(Some(3));
        assert_eq!(collector.take().v[COLUMNS - 2], Some(3));
        assert!(!collector.caps().contains_key("own_threads"));
    }
    // An address nobody here has: all interfaces, and no side to name.
    collector.route(Some("192.0.2.1".parse().unwrap()));
    collector.take();
    assert!(!collector.route_known());
}

/// By hand: `cargo test --release -p deck-health -- --ignored --nocapture`.
#[test]
#[ignore = "measures"]
fn what_one_pass_costs() {
    let mut collector = Collector::new(std::env::temp_dir());
    collector.route(Some("127.0.0.1".parse().unwrap()));
    collector.take();
    let mut took: Vec<u128> = (0..500)
        .map(|_| {
            let began = Instant::now();
            collector.take();
            began.elapsed().as_micros()
        })
        .collect();
    took.sort_unstable();
    println!("one pass: median {} us, p95 {} us", took[250], took[475]);
}

/// Made-up texts of `/proc`.
mod texts {
    use super::proc_text::*;
    use super::*;

    #[test]
    fn stat_counts_the_cores_and_stolen_time_as_busy() {
        let text = "cpu  100 5 50 800 40 1 2 2 0 0\ncpu0 1 2 3 4\ncpu1 1 2 3 4\nintr 9 9\n";
        let got = cpu(text).unwrap();
        assert_eq!(
            (got.cores, got.busy, got.iowait, got.total),
            (2, 160, Some(40), 1000)
        );
        // (Kernels of before 2.6 say less.)
        assert_eq!(cpu("cpu 1 1 1 7\n").unwrap().iowait, None);
        for odd in [
            "",
            "cpu  1 2\n",
            "cpu  a b c d e\n",
            "intr 5\ncpu 1 2 3 4\n",
        ] {
            assert_eq!(cpu(odd), Err(Cap::Failed), "{odd:?}");
        }
    }

    #[test]
    fn load_and_pressure() {
        assert_eq!(load_c("0.52 0.4 0.3 1/200 999\n"), Ok(52));
        assert_eq!(load_c("nan 1 1"), Err(Cap::Failed));
        let text = "some avg10=0.00 avg60=0.10 avg300=0.00 total=12345\nfull avg10=0.00 avg60=0.00 avg300=0.00 total=9\n";
        assert_eq!(waited(text), Ok(12345));
        assert_eq!(waited("full avg10=0.00 total=9\n"), Err(Cap::Failed));
    }

    #[test]
    fn memory_that_is_not_told_is_not_zero() {
        let text = "MemTotal: 4096 kB\nMemFree: 1 kB\nMemAvailable:  2048 kB\nSwapTotal: 1024 kB\nSwapFree: 1000 kB\n";
        let (mem, swap) = memory(text);
        assert_eq!(mem.unwrap().part, 2048 * 1024);
        assert_eq!(swap.unwrap().part, 24 * 1024);
        // (An old kernel has no `MemAvailable`.)
        let (mem, swap) = memory("MemTotal: 4096 kB\nMemFree: 1 kB\nSwapTotal: x\n");
        assert_eq!((mem, swap), (Err(Cap::Unsupported), Err(Cap::Failed)));
        assert_eq!(swapped("pgpgin 5\npswpin 3\npswpout 4\n"), Ok((3, 4)));
        assert_eq!(swapped("pswpin 3\n"), Err(Cap::Unsupported));
    }

    #[test]
    fn a_partition_is_no_disk_of_its_own() {
        let n = "10 0 16 20 30 0 32 40 0 50 60";
        let names = [
            "loop0",
            "sda",
            "sda1",
            "sda12",
            "sdaa",
            "nvme0n1",
            "nvme0n1p1",
            "nvme0n10",
            "dm-0",
            "md0",
            "zram0",
            "mmcblk0",
            "mmcblk0p2",
        ];
        let mut text: String = names
            .iter()
            .enumerate()
            .map(|(i, name)| format!(" 8 {i} {name} {n} 0 0 0 0\n"))
            .collect();
        text.push_str("8 99 sdz 1 2 3\n8 98 sdy a b c d e f g h i j k\nodd\n");
        let got = disks(&text);
        let ids: Vec<&str> = got.iter().map(|d| d.id.as_str()).collect();
        assert_eq!(
            ids,
            [
                "8:1 sda",
                "8:4 sdaa",
                "8:5 nvme0n1",
                "8:7 nvme0n10",
                "8:11 mmcblk0"
            ]
        );
        let sda = &got[0];
        assert_eq!((sda.ops, sda.op_us, sda.busy_us), (40, 60_000, 50_000));
        assert_eq!((sda.rd, sda.wr, sda.queue_us), (8192, 16_384, 60_000));
    }

    #[test]
    fn interfaces_with_their_errors_both_ways() {
        let text = "Inter-| Receive | Transmit\n face |bytes packets|bytes packets\n  eth0: 100 1 2 3 0 0 0 0 200 1 4 5 0 0 0 0\n    lo:9 1 0 0 0 0 0 0 9 1 0 0 0 0 0 0\n  odd: 1 2 3\n";
        let got = proc_text::nets(text);
        assert_eq!(got.len(), 2);
        assert_eq!(
            got[0],
            Net {
                id: "eth0".into(),
                rx: 100,
                tx: 200,
                err: 6,
                drop: 8
            }
        );
    }

    #[test]
    fn the_process_itself_whatever_it_is_called() {
        let text = "7 (a) R (b) S 1 7 7 0 -1 4194560 1 0 0 0 3 4 0 0 20 0 12 0 555 9 33 1\n";
        assert_eq!(threads(text), Ok(12));
        assert_eq!(threads("7 (a"), Err(Cap::Failed));
        assert_eq!(resident("900 300 100 1 0 1 0\n"), Ok(300));
        assert_eq!(resident(""), Err(Cap::Failed));
        assert_eq!(written("rchar: 1\nwrite_bytes: 4096\n"), Ok(4096));
        assert_eq!(written("rchar: 1\n"), Err(Cap::Failed));
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_missing_file_empties_only_its_own_columns() {
        let proc = std::env::temp_dir().join(format!("deck-health-{}", std::process::id()));
        std::fs::create_dir_all(&proc).unwrap();
        std::fs::write(proc.join("loadavg"), "1.5 1 1 1/1 1\n").unwrap();
        std::fs::create_dir_all(proc.join("vmstat")).unwrap();
        let got = system::Source::at(&proc).look(None);
        std::fs::remove_dir_all(&proc).unwrap();
        assert_eq!(got.load_c, Ok(150));
        assert_eq!(got.psi, [Err(Cap::Unsupported); 3]);
        assert_eq!(got.cpu, Err(Cap::Unsupported));
        assert_eq!(got.swapped, Err(Cap::Failed));
        assert!(got.own_cpu_us.is_ok());
    }
}
