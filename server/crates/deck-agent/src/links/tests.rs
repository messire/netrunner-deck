use std::sync::atomic::{AtomicUsize, Ordering::SeqCst};
use std::sync::mpsc;

use super::*;

type Turn = Box<dyn FnMut() -> Next + Send>;

struct Fake {
    turn: Turn,
    ended: mpsc::Sender<bool>,
}

impl Link for Fake {
    fn turn(&mut self) -> Next {
        (self.turn)()
    }

    fn end(&mut self, panicked: bool) {
        let _ = self.ended.send(panicked);
    }
}

fn fake(turn: impl FnMut() -> Next + Send + 'static) -> (Box<dyn Link>, mpsc::Receiver<bool>) {
    let (ended, end) = mpsc::channel();
    let turn = Box::new(turn);
    (Box::new(Fake { turn, ended }), end)
}

fn links() -> Arc<Links> {
    Arc::new(Links::new(|| {}))
}

/// Turns taken one after the other until nobody has one.
fn all(links: &Links) -> usize {
    (0..1000).take_while(|_| links.one(false)).count()
}

fn counted(next: Next) -> (Box<dyn Link>, mpsc::Receiver<bool>, Arc<AtomicUsize>) {
    let turns = Arc::new(AtomicUsize::new(0));
    let count = Arc::clone(&turns);
    let (link, end) = fake(move || {
        count.fetch_add(1, SeqCst);
        next
    });
    (link, end, turns)
}

#[test]
fn a_connection_has_a_turn_at_its_start_and_when_woken() {
    let links = links();
    links.reserve(7);
    // Woken before it is there: its first turn looks at everything anyway.
    links.wake(7);
    assert_eq!(all(&links), 0);
    let (link, _end, turns) = counted(Next::Park(None));
    links.start(7, link);
    assert_eq!((all(&links), turns.load(SeqCst)), (1, 1));
    links.wake(7);
    links.wake(7);
    assert_eq!((all(&links), turns.load(SeqCst)), (1, 2), "once for both");
    // Nobody has these numbers.
    links.wake(8);
    links.forget(7);
    links.wake(7);
    assert_eq!(all(&links), 0);
}

#[test]
fn a_wake_during_a_turn_is_one_more_turn() {
    let links = links();
    let (other, turns) = (Arc::clone(&links), Arc::new(AtomicUsize::new(0)));
    let count = Arc::clone(&turns);
    let (link, _end) = fake(move || {
        if count.fetch_add(1, SeqCst) == 0 {
            other.wake(1);
            other.wake(1);
        }
        Next::Park(None)
    });
    links.start(1, link);
    assert_eq!((all(&links), turns.load(SeqCst)), (2, 2));
}

#[test]
fn an_end_is_told_once_and_a_wake_after_it_is_nothing() {
    let links = links();
    let (link, end, _) = counted(Next::End);
    links.start(1, link);
    assert_eq!(all(&links), 1);
    links.wake(1);
    assert_eq!((all(&links), links.len()), (0, 0));
    assert_eq!(end.iter().collect::<Vec<_>>(), [false]);
}

#[test]
fn a_panic_ends_its_connection_only() {
    let links = links();
    let (bad, end) = fake(|| panic!("a test's panic"));
    let (good, _end, turns) = counted(Next::Park(None));
    links.start(1, bad);
    links.start(2, good);
    assert_eq!(all(&links), 2);
    assert_eq!((end.recv(), links.len()), (Ok(true), 1));
    links.wake(2);
    assert_eq!((all(&links), turns.load(SeqCst)), (1, 2));
}

#[test]
fn a_long_one_goes_behind_the_others() {
    let links = links();
    let order = Arc::new(Mutex::new(Vec::new()));
    for n in 1..=2 {
        let (order, mut left) = (Arc::clone(&order), 2);
        let (link, _) = fake(move || {
            order.lock().unwrap().push(n);
            left -= 1;
            [Next::End, Next::Again][usize::from(left > 0)]
        });
        links.start(n, link);
    }
    all(&links);
    assert_eq!(*order.lock().unwrap(), [1, 2, 1, 2]);
}

#[test]
fn deadlines_come_in_order_and_an_earlier_one_is_told() {
    let told = Arc::new(AtomicUsize::new(0));
    let count = Arc::clone(&told);
    let links = Links::new(move || {
        count.fetch_add(1, SeqCst);
    });
    let now = Instant::now();
    let at = |s| now + Duration::from_secs(s);
    let mut turns = Vec::new();
    for (n, s) in [(1, 20), (2, 30), (3, 10)] {
        let (link, _, count) = counted(Next::Park(Some(at(s))));
        links.start(n, link);
        all(&links);
        turns.push(count);
    }
    assert_eq!(told.load(SeqCst), 2, "the one of 30 s changes nothing");
    assert_eq!(links.due(now), Some(at(10)));
    assert_eq!(all(&links), 0);
    assert_eq!(links.due(at(20)), Some(at(30)));
    assert_eq!(all(&links), 2);
    let counts: Vec<_> = turns.iter().map(|t| t.load(SeqCst)).collect();
    assert_eq!(counts, [2, 1, 2]);
    // One that was woken before its time has no old deadline left.
    links.wake(2);
    assert_eq!(all(&links), 1);
    assert_eq!(links.state().deadlines.len(), 3);
}

#[test]
fn when_the_server_stops_all_end_without_a_turn() {
    let links = links();
    let (parked, first, turns) = counted(Next::Park(None));
    links.start(1, parked);
    all(&links);
    links.reserve(2);
    links.stop();
    let (late, second, late_turns) = counted(Next::Park(None));
    links.start(2, late);
    assert_eq!(all(&links), 2);
    assert_eq!((first.recv(), second.recv()), (Ok(false), Ok(false)));
    assert_eq!((turns.load(SeqCst), late_turns.load(SeqCst)), (1, 0));
    assert!(links.is_empty());
}

#[test]
fn many_threads_lose_no_message_and_never_share_a_connection() {
    const LINKS: u64 = 200;
    const EACH: usize = 500;
    let links = links();
    for _ in 0..4 {
        let links = Arc::clone(&links);
        std::thread::spawn(move || links.work());
    }
    let (done, all_done) = mpsc::channel();
    let mut senders = Vec::new();
    for n in 0..LINKS {
        let (tx, rx) = mpsc::channel::<usize>();
        let (busy, done, mut next) = (AtomicBool::new(false), done.clone(), 0);
        links.reserve(n);
        senders.push(tx);
        let (link, _) = fake(move || {
            assert!(!busy.swap(true, SeqCst), "two workers in one connection");
            while let Ok(got) = rx.try_recv() {
                assert_eq!(got, next, "out of order");
                next += 1;
            }
            busy.store(false, SeqCst);
            if next == EACH {
                let _ = done.send(n);
                return Next::End;
            }
            Next::Park(None)
        });
        links.start(n, link);
    }
    std::thread::scope(|s| {
        for part in senders.chunks(50).enumerate() {
            let links = &links;
            s.spawn(move || {
                for i in 0..EACH {
                    for (k, tx) in part.1.iter().enumerate() {
                        tx.send(i).unwrap();
                        links.wake((part.0 * 50 + k) as u64);
                    }
                }
            });
        }
    });
    let mut ended: Vec<u64> = (0..LINKS)
        .map(|_| all_done.recv_timeout(Duration::from_secs(20)).unwrap())
        .collect();
    ended.sort_unstable();
    assert_eq!(ended, (0..LINKS).collect::<Vec<_>>());
}

#[test]
fn a_thread_of_its_own_hears_a_ring_during_its_turn_at_once() {
    let bell = Arc::new(Bell::default());
    let (tx, rx) = mpsc::channel();
    let ring = Arc::clone(&bell);
    let mut tx = Some(tx);
    let (mut link, end) = fake(move || match (rx.try_recv(), tx.take()) {
        (Ok(()), _) => Next::End,
        (_, Some(tx)) => {
            // An order comes when this turn has already looked for one.
            tx.send(()).unwrap();
            ring.ring();
            Next::Park(None)
        }
        _ => Next::Park(None),
    });
    let begun = Instant::now();
    drive(&mut *link, &bell, Duration::from_secs(20));
    assert!(begun.elapsed() < Duration::from_secs(5));
    assert_eq!(end.recv(), Ok(false));
}

#[test]
fn a_server_after_a_failed_update_keeps_the_connections() {
    let running = Running::new();
    let (first, second) = (Arc::new(AtomicBool::new(true)), Arc::default());
    assert!(running.add(&first) && running.any());
    // One that did not get on its feet leaves the first alone.
    assert!(!running.add(&second) && running.any());
    let third = Arc::new(AtomicBool::new(true));
    assert!(!running.add(&third));
    first.store(false, SeqCst);
    assert!(running.any(), "the first ended, the other has its place");
    third.store(false, SeqCst);
    assert!(!running.any());
}

#[test]
fn who_finds_no_place_waits_for_one_or_for_the_end() {
    let places = Places::new(2);
    let look = Duration::from_millis(5);
    let (a, _b) = (places.take(look, || true), places.take(look, || true));
    assert!(places.take(look, || false).is_none());
    let (tx, rx) = mpsc::channel();
    let more = Arc::clone(&places);
    let third = std::thread::spawn(move || {
        let place = more.take(Duration::from_secs(20), || true);
        tx.send(()).unwrap();
        drop(place);
    });
    assert!(rx.recv_timeout(Duration::from_millis(50)).is_err());
    drop(a);
    rx.recv_timeout(Duration::from_secs(5)).unwrap();
    third.join().unwrap();
    assert_eq!(*places.taken.lock().unwrap(), 1);
}

#[cfg(unix)]
mod sockets {
    use std::io::{Read, Write};
    use std::os::unix::net::UnixStream;

    use super::*;

    struct Running(Arc<Links>, Arc<Watch>, Arc<AtomicBool>);

    fn running() -> Running {
        let (poller, links, watch) = Poller::new().unwrap();
        let on = Arc::new(AtomicBool::new(true));
        let look = Arc::clone(&on);
        std::thread::spawn(move || poller.run(|| look.load(SeqCst)));
        for _ in 0..2 {
            let links = Arc::clone(&links);
            std::thread::spawn(move || links.work());
        }
        Running(links, Arc::new(watch), on)
    }

    /// Reads all there is; ends with the other side.
    fn reader(mut from: UnixStream, to: mpsc::Sender<Vec<u8>>) -> impl FnMut() -> Next {
        from.set_nonblocking(true).unwrap();
        move || loop {
            let mut buf = [0; 16];
            match from.read(&mut buf) {
                Ok(0) => return Next::End,
                Ok(n) => to.send(buf[..n].to_vec()).unwrap(),
                Err(_) => return Next::Park(None),
            }
        }
    }

    #[test]
    fn a_socket_wakes_its_connection_and_its_end_comes_after_the_rest() {
        let Running(links, watch, _) = running();
        let (mut near, far) = UnixStream::pair().unwrap();
        // Before anybody watches.
        near.write_all(b"early").unwrap();
        let (tx, rx) = mpsc::channel();
        links.reserve(5);
        watch.add(&far, 5, false).unwrap();
        let (link, end) = fake(reader(far, tx));
        links.start(5, link);
        let wait = Duration::from_secs(5);
        assert_eq!(rx.recv_timeout(wait).unwrap(), b"early");
        std::thread::sleep(Duration::from_millis(50));
        near.write_all(b"later").unwrap();
        assert_eq!(rx.recv_timeout(wait).unwrap(), b"later");
        near.write_all(b"last").unwrap();
        drop(near);
        assert_eq!(rx.recv_timeout(wait).unwrap(), b"last");
        assert_eq!(end.recv_timeout(wait), Ok(false));
    }

    #[test]
    fn one_that_does_not_read_costs_nobody_else_anything() {
        let Running(links, watch, _) = running();
        let line = "x".repeat(1_000_000);
        let mut keep = Vec::new();
        for n in 0..300 {
            let (near, mut far) = UnixStream::pair().unwrap();
            far.set_nonblocking(true).unwrap();
            watch.add(&far, n, true).unwrap();
            let mut out = crate::hosts::Sending::new(&line);
            let (link, end) = fake(move || match out.go(&mut far, Instant::now()) {
                Ok(true) => Next::End,
                Ok(false) => Next::Park(Some(out.until())),
                Err(_) => Next::End,
            });
            links.start(n, link);
            keep.push((near, end));
        }
        let (mut near, mut far) = UnixStream::pair().unwrap();
        far.set_nonblocking(true).unwrap();
        watch.add(&far, 1000, true).unwrap();
        let begun = Instant::now();
        let mut out = crate::hosts::Sending::new("an order");
        let (link, _) = fake(move || match out.go(&mut far, Instant::now()) {
            Ok(false) => Next::Park(Some(out.until())),
            _ => Next::End,
        });
        links.start(1000, link);
        let mut got = String::new();
        near.read_to_string(&mut got).unwrap();
        assert_eq!(got, "an order\n");
        assert!(begun.elapsed() < Duration::from_secs(1));
        // One of them reads after all: it gets the whole line.
        let (mut slow, end) = keep.swap_remove(17);
        let mut got = String::new();
        slow.read_to_string(&mut got).unwrap();
        assert_eq!(got.len(), line.len() + 1);
        assert_eq!(end.recv_timeout(Duration::from_secs(5)), Ok(false));
        // The others are given up after their time.
        let (_near, end) = keep.pop().unwrap();
        assert_eq!(end.recv_timeout(Duration::from_secs(10)), Ok(false));
    }

    #[test]
    fn a_deadline_comes_while_no_socket_says_anything_and_the_stop_too() {
        let Running(links, _watch, on) = running();
        let begun = Instant::now();
        let (tx, rx) = mpsc::channel();
        let (link, end) = fake(move || {
            let _ = tx.send(begun.elapsed());
            Next::Park(Some(Instant::now() + Duration::from_millis(100)))
        });
        links.start(1, link);
        let wait = Duration::from_secs(5);
        rx.recv_timeout(wait).unwrap();
        let second = rx.recv_timeout(wait).unwrap();
        assert!(second >= Duration::from_millis(100) && second < Duration::from_millis(900));
        on.store(false, SeqCst);
        assert_eq!(end.recv_timeout(wait), Ok(false));
    }
}
