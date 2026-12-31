use std::sync::atomic::{AtomicI64, AtomicUsize};

use deck_health::history::History;
use deck_health::view::{Cover, Line, Side, Support};
use deck_health::wire::{Ask, Cell, Row, LINK};
use serde_json::json;

use super::*;
use crate::bridge::fake;
use crate::herdr;

const HEADER: [&str; 4] = ["cpu_pm", "mem_avail_mib", "net_err", "net_drop"];
const QUARTER: u64 = 15 * MINUTE;

/// A node whose server keeps a history as the real one does, by a clock of
/// its own.
struct Node {
    at: Endpoint,
    history: Mutex<History>,
    seq: AtomicUsize,
    /// How far its clock is ahead of Deck's.
    ahead: AtomicI64,
    asks: Mutex<Vec<Ask>>,
    /// The rows it told, by their number.
    told: Mutex<Vec<u64>>,
    /// What it says next instead of a page.
    says: Mutex<Vec<Value>>,
    /// It never answers.
    hangs: AtomicBool,
}

impl Node {
    fn new(name: &str) -> Arc<Node> {
        let socket = format!("/{name}");
        let at = Endpoint::parse(&format!("dev@{name}.example.com:{socket}")).unwrap();
        let limits = history::Limits::default();
        let history = History::open(None, "run".into(), &HEADER, limits, utc_ms());
        let node = Arc::new(Node {
            at,
            history: Mutex::new(history),
            seq: AtomicUsize::new(0),
            ahead: AtomicI64::new(0),
            asks: Mutex::default(),
            told: Mutex::default(),
            says: Mutex::default(),
            hangs: AtomicBool::new(false),
        });
        let its = node.clone();
        fake::answer(&socket, move |request| its.answer(request));
        node.up();
        node
    }

    /// Its lane is up, as after a call.
    fn up(&self) {
        lanes::pretend(&self.at.machine(), |_, traffic| Ok(fake::link(traffic)));
        herdr::call(&self.at, "ping", json!({})).unwrap();
    }

    fn cut(&self) {
        lanes::close(&self.at.machine());
    }

    fn now(&self) -> u64 {
        utc_ms().saturating_add_signed(self.ahead.load(Ordering::SeqCst))
    }

    /// Measured every 5 s between these times, `cpu_pm` as given.
    fn measured(&self, from: u64, to: u64, cpu: i64) {
        let mut history = lock(&self.history);
        for at in (from + 5000..=to).step_by(5000) {
            let seq = self.seq.fetch_add(1, Ordering::SeqCst) as u64 + 1;
            let v: Vec<Cell> = vec![Some(cpu), Some(4000), Some(0), Some(0)];
            let up = seq * 5000;
            history.push(Row {
                seq,
                at,
                up,
                span: 5000,
                v,
            });
        }
    }

    fn answer(&self, request: &Value) -> Option<Value> {
        let result = match request["method"].as_str().unwrap() {
            "ping" => json!({}),
            "deck.health.pulse" if self.hangs.load(Ordering::SeqCst) => return None,
            "deck.health.pulse" => json!({ "b": [100, 5, 0, 300, 500, 0, 2, 1, 15000] }),
            "deck.health.detail" => {
                let on = request["params"]["on"] == true;
                json!({ "until": on.then(|| self.now() + 60_000) })
            }
            "deck.health.read" => {
                let ask: Ask = serde_json::from_value(request["params"].clone()).unwrap();
                lock(&self.asks).push(ask.clone());
                if let Some(says) = lock(&self.says).pop() {
                    return Some(says);
                }
                let page = lock(&self.history).read(&ask, self.now());
                lock(&self.told).extend(page.rows.iter().map(|row| row.seq));
                serde_json::to_value(page).unwrap()
            }
            other => panic!("{other}"),
        };
        Some(json!({ "result": result }))
    }

    fn asks(&self) -> Vec<Ask> {
        lock(&self.asks).clone()
    }
}

/// Deck with these nodes, a beat and a row every `every` ms, and its files.
struct Deck {
    health: Health,
    dir: PathBuf,
}

fn setup(dir: &Path, nodes: &[&Arc<Node>], every: u64) -> Setup {
    let known: Vec<Known> = nodes
        .iter()
        .map(|node| Known {
            at: node.at.clone(),
            connected: true,
        })
        .collect();
    Setup {
        every: Duration::from_millis(every),
        ..Setup::new(dir, Box::new(move || known.clone()))
    }
}

impl Deck {
    fn with(name: &str, nodes: &[&Arc<Node>], every: u64) -> Deck {
        let name = format!("deck-health-{name}-{}", std::process::id());
        let dir = std::env::temp_dir().join(name);
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let health = Health::start(setup(&dir, nodes, every));
        Deck { health, dir }
    }

    /// Looks as the window does, until it is as wanted.
    fn view_until(&self, node: &Node, range: u64, wanted: impl Fn(&View) -> bool) -> View {
        let began = Instant::now();
        loop {
            let asked = Instant::now();
            let view = self.health.view(&node.at, range, "t");
            // Nobody waits for the node.
            assert!(asked.elapsed() < Duration::from_secs(1));
            if wanted(&view) {
                return view;
            }
            assert!(began.elapsed() < Duration::from_secs(15), "{view:#?}");
            std::thread::sleep(Duration::from_millis(30));
        }
    }

    fn whole(&self, node: &Node, range: u64) -> View {
        self.view_until(node, range, |view| {
            let node = cover(view, Side::Node);
            node.age_ms.is_some() && !node.loading
        })
    }
}

impl Drop for Deck {
    fn drop(&mut self) {
        self.health.stop();
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

fn cover(view: &View, side: Side) -> &Cover {
    view.cover.iter().find(|c| c.side == side).unwrap()
}

fn line<'a>(view: &'a View, side: Side, col: &str) -> &'a Line {
    let mut lines = view.lines.iter();
    lines.find(|l| l.side == side && l.col == col).unwrap()
}

fn settles(what: impl Fn() -> bool) -> bool {
    let began = Instant::now();
    while !what() && began.elapsed() < Duration::from_secs(10) {
        std::thread::sleep(Duration::from_millis(5));
    }
    what()
}

#[test]
fn the_first_view_is_there_at_once_and_the_rest_comes() {
    let node = Node::new("early");
    let now = node.now();
    node.measured(now - QUARTER, now, 300);
    let deck = Deck::with("early", &[&node], 200);
    // The brief is there before the history.
    lock(&node.says).push(json!({ "result": { "wait_ms": 700 } }));
    let early = deck.view_until(&node, QUARTER, |view| view.early);
    assert!(cover(&early, Side::Node).loading);
    assert!(line(&early, Side::Node, "cpu_pm")
        .mean
        .iter()
        .all(Option::is_none));
    let view = deck.whole(&node, QUARTER);
    assert!(!view.early && view.connected && view.support == Support::Yes);
    let cpu = &line(&view, Side::Node, "cpu_pm").mean;
    assert!(cpu.len() <= 120, "{}", cpu.len());
    let known = cpu.iter().flatten().count();
    assert!(known + 2 >= cpu.len(), "{known} of {}", cpu.len());
    assert!(cpu.iter().flatten().all(|v| *v == 300));
    assert!(line(&view, Side::Node, "disk_lat_us")
        .mean
        .iter()
        .all(Option::is_none));
}

#[test]
fn the_node_is_asked_again_after_the_time_it_says_and_not_before() {
    let node = Node::new("wait");
    let now = node.now();
    node.measured(now - QUARTER, now, 300);
    lock(&node.says).push(json!({ "result": { "wait_ms": 600 } }));
    let deck = Deck::with("wait", &[&node], 10_000);
    let began = Instant::now();
    deck.health.view(&node.at, QUARTER, "t");
    assert!(settles(|| node.asks().len() == 1));
    let whole = deck.whole(&node, QUARTER);
    assert!(began.elapsed() >= Duration::from_millis(600));
    assert!(cover(&whole, Side::Node).gaps.is_empty(), "{whole:#?}");
    // The same page, once more.
    let asks = node.asks();
    assert_eq!((asks[0].step, &asks[0].cols), (asks[1].step, &asks[1].cols));
}

#[test]
fn nothing_is_fetched_twice_and_the_chart_comes_before_the_durations() {
    let node = Node::new("once");
    let now = node.now();
    node.measured(now - 3 * 60 * MINUTE, now, 300);
    let deck = Deck::with("once", &[&node], 10_000);
    deck.whole(&node, 60 * MINUTE);
    let asks = node.asks();
    let calls = |ask: &Ask| ask.cols == [history::CALLS];
    let first = asks.iter().position(calls).unwrap();
    let chart = asks.iter().rposition(|ask| ask.step > 0 && !calls(ask));
    assert!(chart.unwrap() < first, "{asks:#?}");
    // A shorter period, and the same one again.
    deck.whole(&node, QUARTER);
    let had = node.asks().len();
    for range in [60 * MINUTE, QUARTER, 60 * MINUTE] {
        deck.whole(&node, range);
        std::thread::sleep(Duration::from_millis(50));
    }
    // At most the step that is still being measured, when the test takes long.
    for ask in &node.asks()[had..] {
        let open = node.now() - ask.step.max(MINUTE) - MINUTE;
        assert!(ask.after.is_some() || ask.from >= Some(open), "{ask:#?}");
    }
    let mut told = lock(&node.told).clone();
    let all = told.len();
    told.sort_unstable();
    told.dedup();
    // (The two minutes of now are asked for with the first period, too.)
    assert_eq!(told.len(), all);
}

#[test]
fn what_was_measured_during_a_cut_is_there_afterwards() {
    let node = Node::new("cut");
    // It is five minutes earlier there, for now.
    let end = utc_ms();
    let cut = end - 5 * MINUTE;
    node.ahead.store(-(5 * MINUTE as i64), Ordering::SeqCst);
    node.measured(cut - 12 * MINUTE, cut, 300);
    let deck = Deck::with("cut", &[&node], 200);
    let before = deck.whole(&node, QUARTER);
    assert!(before.connected);
    node.cut();
    let away = deck.view_until(&node, QUARTER, |view| !view.connected);
    // What was fetched is still shown, with its age.
    assert_eq!(away.support, Support::Yes);
    assert!(!cover(&away, Side::Node).loading);
    assert!(
        line(&away, Side::Node, "cpu_pm")
            .mean
            .iter()
            .flatten()
            .count()
            > 20
    );
    // It goes on measuring, but for a minute.
    node.measured(cut, cut + 2 * MINUTE, 400);
    node.measured(cut + 3 * MINUTE, end, 500);
    node.ahead.store(0, Ordering::SeqCst);
    let had = lock(&node.told).len();
    node.up();
    let after = deck.view_until(&node, QUARTER, |view| {
        let cpu = &line(view, Side::Node, "cpu_pm").max;
        view.connected && cpu.contains(&Some(500)) && !cover(view, Side::Node).loading
    });
    let cpu = &line(&after, Side::Node, "cpu_pm").max;
    assert!(cpu.contains(&Some(400)) && cpu.contains(&Some(300)));
    let gaps = &cover(&after, Side::Node).gaps;
    let [[from, to]] = gaps[..] else {
        panic!("{gaps:?}");
    };
    let near = |a: u64, b: u64| a.abs_diff(b) < 2500;
    assert!(
        near(from, cut + 2 * MINUTE) && near(to, cut + 3 * MINUTE),
        "{gaps:?}"
    );
    // Only what is new was fetched.
    let told = lock(&node.told)[had..].to_vec();
    assert!(told.iter().all(|seq| *seq > 12 * 12), "{told:?}");
}

#[test]
fn an_older_server_is_asked_once_for_each_connection() {
    let node = Node::new("aged");
    let old =
        json!({ "error": { "message": "invalid request: unknown variant `deck.health.read`" } });
    lock(&node.says).extend([old.clone(), old]);
    let deck = Deck::with("aged", &[&node], 60_000);
    let view = deck.view_until(&node, QUARTER, |view| view.support == Support::Old);
    // Deck's own half is there all the same.
    assert!(view.connected && !cover(&view, Side::Node).loading);
    for _ in 0..5 {
        deck.health.view(&node.at, QUARTER, "t");
        std::thread::sleep(Duration::from_millis(20));
    }
    assert_eq!(node.asks().len(), 1);
    // Another build may be there now: once more.
    deck.health.renew(&node.at);
    deck.health.view(&node.at, QUARTER, "t");
    assert!(settles(|| node.asks().len() == 2));
}

#[test]
fn a_server_that_was_never_reached_is_away() {
    let node = Node::new("away");
    node.cut();
    let deck = Deck::with("away", &[&node], 60_000);
    let view = deck.view_until(&node, QUARTER, |view| view.support == Support::Away);
    assert!(!view.connected);
    assert!(!cover(&view, Side::Node).loading);
    assert!(node.asks().is_empty());
}

#[test]
fn a_node_that_hangs_delays_no_other() {
    let (well, ill) = (Node::new("well"), Node::new("ill"));
    ill.hangs.store(true, Ordering::SeqCst);
    let now = well.now();
    well.measured(now - QUARTER, now, 200);
    let deck = Deck::with("two", &[&ill, &well], 200);
    let place = |name: &str| LINK.iter().position(|col| *col == name).unwrap();
    let rows = |node: &Node| -> Vec<Row> {
        let of = lock(&deck.health.inner.nodes).get(&node.at).cloned();
        let series = of.and_then(|node| node.series.get().cloned());
        let Some(series) = series else {
            return Vec::new();
        };
        let series = lock(&series);
        series
            .history
            .rows(0, u64::MAX)
            .into_iter()
            .cloned()
            .collect()
    };
    let enough = |node: &Node| rows(node).len() >= 4;
    assert!(settles(|| enough(&well) && enough(&ill)));
    let last = |node: &Node, col: &str| rows(node).last().unwrap().v[place(col)];
    assert!(settles(|| last(&well, "rtt_us").is_some()));
    assert_eq!(last(&well, "b_cpu_pm"), Some(300));
    assert_eq!(last(&ill, "talk_up"), Some(1));
    // Unknown, not 0.
    assert_eq!((last(&ill, "rtt_us"), last(&ill, "b_cpu_pm")), (None, None));
    // One brief is counted in one row.
    let errors: i64 = rows(&well)
        .iter()
        .filter_map(|r| r.v[place("b_net_err")])
        .sum();
    let beats = fake::requests("/well") as i64;
    assert!((2..=2 * beats).contains(&errors), "{errors} of {beats}");
    // The history of one is not that of the other.
    deck.whole(&well, QUARTER);
    assert!(ill.asks().is_empty());
}

#[test]
fn a_screen_that_closes_ends_the_reading() {
    let node = Node::new("closes");
    let now = node.now();
    node.measured(now - QUARTER, now, 300);
    lock(&node.says).push(json!({ "result": { "wait_ms": 300 } }));
    let deck = Deck::with("closes", &[&node], 60_000);
    deck.health.view(&node.at, QUARTER, "first");
    assert!(settles(|| node.asks().len() == 1));
    deck.health.cancel("another");
    deck.health.cancel("first");
    std::thread::sleep(Duration::from_millis(600));
    assert_eq!(node.asks().len(), 1);
    // Opened again it goes on; an old ticket ends nothing.
    deck.health.view(&node.at, QUARTER, "second");
    deck.health.cancel("first");
    assert!(settles(|| node.asks().len() > 1));
}

#[test]
fn both_sides_are_measured_in_detail_until_it_ends() {
    let node = Node::new("detail");
    node.ahead.store(3_600_000, Ordering::SeqCst);
    let now = node.now();
    node.measured(now - QUARTER, now, 300);
    let deck = Deck::with("detail", &[&node], 60_000);
    let view = deck.whole(&node, QUARTER);
    // An hour apart, and the times are Deck's.
    assert!(cover(&view, Side::Node).gaps.is_empty());
    let until = deck.health.detail(&node.at, true).unwrap().unwrap();
    assert!(until.abs_diff(utc_ms() + 60_000) < 5000);
    let every = |view: &View| cover(view, Side::Desk).every_ms;
    deck.view_until(&node, QUARTER, |view| every(view) == Some(1000));
    assert_eq!(deck.health.detail(&node.at, false).unwrap(), None);
    deck.view_until(&node, QUARTER, |view| every(view) == Some(5000));
}

#[test]
fn all_that_deck_keeps_has_one_quota() {
    for links in [1, 3, 4, 10, 64, 500] {
        assert!(share(links) * links as u64 <= LINKS_QUOTA, "{links}");
        assert!(share(links) <= LINKS_QUOTA / 3);
    }
    assert!(share(0) > 0 && DESK_QUOTA + LINKS_QUOTA == 32 << 20);
    // Who comes later takes from those who are there.
    let nodes: Vec<_> = (0..5).map(|i| Node::new(&format!("share-{i}"))).collect();
    let all: Vec<_> = nodes.iter().collect();
    let deck = Deck::with("share", &all, 200);
    let quota = |node: &Arc<super::Node>| Some(lock(node.series.get()?).history.quota());
    let there = || deck.health.inner.all();
    assert!(settles(|| {
        let nodes = there();
        nodes.len() == 5 && nodes.iter().all(|node| quota(node) == Some(share(5)))
    }));
}

#[test]
fn a_live_ask_is_for_a_little_page() {
    let node = Node::new("little");
    let deck = Deck::with("little", &[&node], 10_000);
    let now = node.now();
    node.measured(now - 2 * MINUTE, now, 300);
    deck.whole(&node, QUARTER);
    deck.health.detail(&node.at, true).unwrap();
    let live = |ask: &Ask| ask.after.is_some();
    deck.view_until(&node, QUARTER, |_| node.asks().iter().any(live));
    let asks = node.asks();
    let mut live = asks.iter().filter(|ask| live(ask));
    assert!(live.all(|ask| ask.max <= 6 * 1024), "{asks:#?}");
}

#[test]
fn a_restart_keeps_what_was_measured_and_a_removed_server_leaves_nothing() {
    let node = Node::new("kept");
    let deck = Deck::with("kept", &[&node], 200);
    let rtts = |view: &View| {
        line(view, Side::Link, "rtt_us")
            .max
            .iter()
            .flatten()
            .count()
    };
    deck.view_until(&node, 60 * MINUTE, |view| rtts(view) > 0);
    deck.health.stop();
    node.cut();
    super::super::forget(&node.at);
    let files = deck.health.inner.folder(&node.at);
    assert!(files.exists());
    let saved = Arc::new(AtomicBool::new(true));
    let (at, is) = (node.at.clone(), saved.clone());
    let known = move || {
        let saved = is.load(Ordering::SeqCst);
        let known = Known {
            at: at.clone(),
            connected: true,
        };
        saved.then_some(known).into_iter().collect()
    };
    let again = Health::start(Setup::new(&deck.dir, Box::new(known)));
    // Seen from disk, a moment later: the server is not reached.
    let seen = || again.view(&node.at, 60 * MINUTE, "t");
    assert_ne!(seen().support, Support::Away);
    assert!(settles(|| rtts(&seen()) > 0));
    assert_eq!((seen().support, seen().connected), (Support::Yes, false));
    saved.store(false, Ordering::SeqCst);
    again.forget(&node.at);
    assert!(settles(|| !files.exists()));
}

#[test]
fn who_does_not_want_it_measured_is_not_measured() {
    let node = Node::new("refuses");
    let now = node.now();
    node.measured(now - QUARTER, now, 300);
    let deck = Deck::with("refuses", &[], 60_000);
    let file = deck.dir.join("health.json");
    std::fs::write(
        &file,
        r#"{"collect": false, "limits": {"cpu_pm": {"over": 1, "back": 5}}}"#,
    )
    .unwrap();
    let quiet = Health::start(setup(&deck.dir, &[&node], 50));
    std::thread::sleep(Duration::from_millis(300));
    // (The one that brought the lane up.)
    assert_eq!(fake::requests("/refuses"), 1);
    // The node's own history is another matter.
    quiet.view(&node.at, QUARTER, "t");
    assert!(settles(|| !node.asks().is_empty()));
    // Nonsense is as if not there.
    std::fs::write(&file, "{").unwrap();
    assert!(settings(&file).0);
}
