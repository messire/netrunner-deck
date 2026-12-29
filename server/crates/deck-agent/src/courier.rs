//! The orders of a server to one host (`deck.agent.inbox`): what each is, how
//! they wait for a connection, and when a host of an older build is asked to
//! replace itself. Nothing that was written may be lost with that: neither an
//! order the host has not read nor a message its `claude` has not taken.

use std::collections::{BTreeMap, BTreeSet, HashMap, VecDeque};
use std::sync::mpsc;
use std::time::Duration;

use crate::echoes::Words;
use crate::Op;

/// Orders kept for a host that is not connected.
pub const MAX_WAITING: usize = 32;
/// So long nothing may have happened before a host is asked to replace
/// itself: a message sent by the server of before begins its turn by then.
pub const QUIET_MS: u64 = 3_000;
/// So long an idle host that was asked has to go. One that cannot goes on
/// running, and is given its orders then.
const UPGRADE_MS: u64 = 3_000;
/// One that refused (a message waits there) is asked again after this.
const REFUSED_MS: u64 = 60_000;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Kind {
    /// The answer to this request: only the host that asked may get it.
    Answer(String),
    Upgrade,
    Restart,
    /// The last one of all: nothing is written after it.
    Leave,
    /// Lost, or done for nothing, if the host goes meanwhile.
    Lasting,
    /// Ends the turn that runs. While none does, it is for the messages before it.
    Interrupt,
    /// Means something only now.
    AtOnce,
}

/// One operation for a host.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Order {
    pub line: String,
    pub kind: Kind,
    /// Of the message it gives to `claude`.
    pub words: Option<Words>,
}

impl Order {
    pub fn new(op: &Op) -> Order {
        Order {
            line: op.to_line(),
            kind: match op {
                Op::Respond { request_id, .. } => Kind::Answer(request_id.clone()),
                Op::Upgrade => Kind::Upgrade,
                Op::Restart => Kind::Restart,
                Op::Leave { .. } => Kind::Leave,
                Op::Interrupt => Kind::Interrupt,
                Op::Note { .. } | Op::Attempt { .. } | Op::LoginChanges { .. } => Kind::AtOnce,
                Op::Send { .. } | Op::Set { .. } | Op::Resume { .. } | Op::Rewind { .. } => {
                    Kind::Lasting
                }
            },
            words: match op {
                Op::Send { text, id, .. } | Op::Rewind { text, id, .. } => Some(Words {
                    id: id.clone(),
                    text: text.clone(),
                }),
                _ => None,
            },
        }
    }

    fn is_answer(&self) -> bool {
        matches!(self.kind, Kind::Answer(_))
    }
}

/// What became of an order.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Given {
    Sent,
    /// Until the host connects.
    Waits,
    /// Too many wait already: it was not taken.
    Full,
}

/// Tells a connection that there is an order for it, or that another one has
/// its place.
pub type Wake = Box<dyn Fn() + Send + Sync>;

/// The way to one connection.
struct Line {
    /// (`None` only while it is dropped: the connection must find the channel
    /// closed when it is woken.)
    tx: Option<mpsc::Sender<Order>>,
    wake: Wake,
}

impl Line {
    fn send(&self, order: Order) -> Result<(), Order> {
        let Some(tx) = &self.tx else {
            return Err(order);
        };
        tx.send(order).map_err(|mpsc::SendError(order)| order)?;
        (self.wake)();
        Ok(())
    }
}

impl Drop for Line {
    fn drop(&mut self) {
        self.tx = None;
        (self.wake)();
    }
}

impl std::fmt::Debug for Line {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_tuple("Line").field(&self.tx).finish()
    }
}

/// The orders of one agent: to the connection of its host, or kept for it.
#[derive(Debug, Default)]
pub struct Inbox {
    /// The connection, by a number of its own; a later one has a higher one.
    link: Option<(u64, Line)>,
    /// Connections that have not ended: a new one is given nothing before
    /// those of before gave back what they did not send.
    open: BTreeSet<u64>,
    back: BTreeMap<u64, Vec<Order>>,
    waiting: VecDeque<Order>,
}

impl Inbox {
    /// The connection orders go to.
    pub fn number(&self) -> Option<u64> {
        self.link.as_ref().map(|(n, _)| *n)
    }

    pub fn is_linked(&self) -> bool {
        self.link.is_some()
    }

    pub fn nothing_waits(&self) -> bool {
        self.waiting.is_empty() && self.back.is_empty()
    }

    pub fn give(&mut self, order: Order) -> Given {
        if self.waiting.len() >= MAX_WAITING {
            return Given::Full;
        }
        self.waiting.push_back(order);
        self.flush();
        if self.is_linked() {
            Given::Sent
        } else {
            Given::Waits
        }
    }

    /// The last order. It has room always.
    pub fn leave(&mut self, order: Order) {
        self.waiting.push_back(order);
        self.flush();
    }

    /// Lets the connections go. Says whether all have ended, and given back
    /// what they did not send.
    pub fn close(&mut self) -> bool {
        self.link = None;
        self.open.is_empty()
    }

    /// What no host was given and none will be.
    pub fn rest(&mut self) -> Vec<Order> {
        self.link = None;
        let back = std::mem::take(&mut self.back).into_values().flatten();
        back.chain(std::mem::take(&mut self.waiting)).collect()
    }

    /// The host connected; `wake` is called after each order.
    pub fn link(&mut self, number: u64, wake: Wake) -> mpsc::Receiver<Order> {
        let (tx, rx) = mpsc::channel();
        self.link = Some((number, Line { tx: Some(tx), wake }));
        self.open.insert(number);
        self.flush();
        rx
    }

    /// A connection ended, with orders that were not sent: they go to the
    /// next one, before all that came later. `same_host`: it has the pane.
    pub fn unlink(&mut self, number: u64, mut unsent: Vec<Order>, same_host: bool) {
        if self.number() == Some(number) {
            self.link = None;
        }
        self.open.remove(&number);
        unsent.retain(|o| same_host || !o.is_answer());
        self.back.insert(number, unsent);
        self.flush();
    }

    /// Another host has the pane.
    pub fn new_host(&mut self) {
        self.link = None;
        self.waiting.retain(|o| !o.is_answer());
        for orders in self.back.values_mut() {
            orders.retain(|o| !o.is_answer());
        }
    }

    fn flush(&mut self) {
        let newest = self.number();
        if self.open.iter().any(|n| Some(*n) != newest) {
            return;
        }
        for (_, orders) in std::mem::take(&mut self.back).into_iter().rev() {
            for order in orders.into_iter().rev() {
                self.waiting.push_front(order);
            }
        }
        while let Some((_, line)) = &self.link {
            let Some(order) = self.waiting.pop_front() else {
                return;
            };
            if let Err(order) = line.send(order) {
                self.waiting.push_front(order);
                self.link = None;
            }
        }
    }
}

/// What the server knows of the host while it has orders for it.
#[derive(Debug, Clone, Copy)]
pub struct View {
    /// `None` while a turn runs.
    pub idle_since: Option<u64>,
    /// It was idle and silent for [`QUIET_MS`], and its `claude` has taken
    /// every message.
    pub quiet: bool,
    /// Something is still to come of its last turn (`Owed::lets_go`): it does
    /// not go before that.
    pub owed: bool,
}

/// One connection's orders, in the order they are written.
#[derive(Debug, Default)]
pub struct Courier {
    /// It is of an older build, to be replaced when it is quiet.
    outdated: bool,
    upgrade: Option<Order>,
    not_before_ms: u64,
    /// Such a host stops its `claude` at the end of the turn, with whatever
    /// waits in its stdin: this too is for a quiet moment.
    restart: Option<Order>,
    /// When it was asked to replace itself, until it is clear that it stays.
    asked_ms: Option<u64>,
    wrote_ms: u64,
    left: bool,
    queue: VecDeque<Order>,
}

impl Courier {
    pub fn new(outdated: bool) -> Courier {
        Courier {
            outdated,
            upgrade: outdated.then(|| Order::new(&Op::Upgrade)),
            ..Courier::default()
        }
    }

    pub fn take(&mut self, order: Order) {
        self.queue.push_back(order);
    }

    /// The host did not replace itself, as a message would have been lost.
    pub fn refused(&mut self, now_ms: u64) {
        self.asked_ms = None;
        self.not_before_ms = now_ms + REFUSED_MS;
        self.upgrade = Some(Order::new(&Op::Upgrade));
    }

    /// What to write now.
    pub fn next(&mut self, now_ms: u64, view: View) -> Option<Order> {
        if self.left {
            return None;
        }
        if let Some(asked) = self.asked_ms {
            let had_its_time = |since: u64| now_ms >= since.max(asked) + UPGRADE_MS;
            if view.idle_since.is_some_and(had_its_time) {
                self.asked_ms = None;
            } else {
                // What it has not read when it goes is lost.
                let message = self.queue.iter().position(|o| o.words.is_some());
                let now = |(at, o): (usize, &Order)| match o.kind {
                    Kind::Answer(_) | Kind::AtOnce | Kind::Leave => true,
                    // Before the message it is for, it would stop nothing.
                    Kind::Interrupt => view.idle_since.is_none() || message.is_none_or(|m| at < m),
                    _ => false,
                };
                let at = self.queue.iter().enumerate().position(now)?;
                self.left = self.queue[at].kind == Kind::Leave;
                return self.queue.remove(at);
            }
        }
        while let Some(order) = self.queue.pop_front() {
            if self.outdated && order.kind == Kind::Restart {
                self.restart = Some(order);
                continue;
            }
            self.wrote_ms = now_ms;
            self.left = order.kind == Kind::Leave;
            return Some(order);
        }
        if !view.quiet || now_ms < self.wrote_ms + QUIET_MS {
            return None;
        }
        if now_ms >= self.not_before_ms && !view.owed {
            if let Some(upgrade) = self.upgrade.take() {
                self.asked_ms = Some(now_ms);
                return Some(upgrade);
            }
        }
        self.restart.take()
    }

    /// When to look again although no order came; `None`: no need.
    pub fn pause(&self) -> Option<Duration> {
        if self.asked_ms.is_some() {
            Some(Duration::from_millis(50))
        } else if self.wants_quiet() {
            Some(Duration::from_secs(1))
        } else {
            None
        }
    }

    pub fn wants_quiet(&self) -> bool {
        self.upgrade.is_some() || self.restart.is_some()
    }

    /// What was not written. (A host is asked to upgrade by whoever has its
    /// next connection.)
    pub fn rest(self) -> impl Iterator<Item = Order> {
        self.queue.into_iter().chain(self.restart)
    }
}

/// The answers that were written to a host, each with the connections (of
/// events and of orders) it had then. The host closes a request at once when
/// it reads the answer; so when both are new and the request is still open,
/// the answer did not arrive.
#[derive(Debug, Default)]
pub struct Answers {
    sent: HashMap<String, (u64, u64)>,
}

impl Answers {
    pub fn sent(&mut self, request_id: &str, events: u64, inbox: u64) {
        self.sent.insert(request_id.into(), (events, inbox));
    }

    /// Its request is closed, or it is on its way again.
    pub fn forget(&mut self, request_id: &str) {
        self.sent.remove(request_id);
    }

    /// Those that went over connections of before.
    pub fn of_before(&self, events: u64, inbox: u64) -> Vec<String> {
        let old = |(e, i): &(u64, u64)| *e != events && *i != inbox;
        let ids = self.sent.iter().filter(|(_, link)| old(link));
        ids.map(|(id, _)| id.clone()).collect()
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn quiet() -> Wake {
        Box::new(|| {})
    }

    #[test]
    fn a_connection_is_woken_when_it_can_see_why() {
        type Seen = Result<Order, mpsc::TryRecvError>;
        let (tell, seen) = mpsc::channel::<Seen>();
        let orders = std::sync::Arc::new(std::sync::Mutex::new(None));
        let look = std::sync::Arc::clone(&orders);
        // What the connection finds in the moment it is woken.
        let wake = move || {
            let orders = look.lock().unwrap();
            if let Some(rx) = &*orders {
                let rx: &mpsc::Receiver<Order> = rx;
                let _ = tell.send(rx.try_recv());
            }
        };
        let mut inbox = Inbox::default();
        let rx = inbox.link(1, Box::new(wake));
        *orders.lock().unwrap() = Some(rx);
        inbox.give(send("one"));
        assert_eq!(seen.try_iter().collect::<Vec<_>>(), [Ok(send("one"))]);
        // Another connection has its place: its channel is closed by then.
        let _second = inbox.link(2, quiet());
        let closed = Err(mpsc::TryRecvError::Disconnected);
        assert_eq!(seen.try_iter().collect::<Vec<_>>(), [closed]);
    }

    fn send(text: &str) -> Order {
        Order::new(&Op::from_request("send", &json!({ "text": text })).unwrap())
    }

    fn answer(id: &str) -> Order {
        let params = json!({ "request_id": id, "response": { "behavior": "deny", "message": "" } });
        Order::new(&Op::from_request("respond", &params).unwrap())
    }

    fn all(rx: &mpsc::Receiver<Order>) -> Vec<Order> {
        rx.try_iter().collect()
    }

    #[test]
    fn what_a_broken_inbox_did_not_send_comes_first_in_the_next() {
        let mut inbox = Inbox::default();
        assert_eq!(inbox.give(send("a")), Given::Waits);
        let rx = inbox.link(1, quiet());
        assert_eq!(inbox.give(send("b")), Given::Sent);
        assert_eq!(all(&rx), [send("a"), send("b")]);
        // It breaks with two unsent; one more comes before the host is back.
        inbox.unlink(1, vec![send("b"), answer("q")], true);
        assert_eq!(inbox.give(send("c")), Given::Waits);
        let rx = inbox.link(2, quiet());
        assert_eq!(all(&rx), [send("b"), answer("q"), send("c")]);
        assert!(inbox.nothing_waits());
    }

    #[test]
    fn a_new_link_waits_for_what_the_old_one_gives_back() {
        let mut inbox = Inbox::default();
        let first = inbox.link(1, quiet());
        inbox.give(send("a"));
        let second = inbox.link(2, quiet());
        assert_eq!(inbox.give(send("c")), Given::Sent);
        let third = inbox.link(3, quiet());
        inbox.give(send("d"));
        assert!(all(&second).is_empty() && all(&third).is_empty());
        assert!(!inbox.nothing_waits());
        // The later of the two ends first.
        inbox.unlink(2, vec![send("b")], true);
        assert!(all(&third).is_empty());
        inbox.unlink(1, all(&first), true);
        assert_eq!(all(&third), [send("a"), send("b"), send("c"), send("d")]);
        inbox.give(send("e"));
        assert_eq!(all(&third), [send("e")]);
    }

    #[test]
    fn an_answer_is_only_for_the_host_that_asked() {
        let mut inbox = Inbox::default();
        inbox.give(answer("1"));
        inbox.give(send("b"));
        inbox.new_host();
        inbox.unlink(1, vec![answer("2"), send("a")], false);
        assert_eq!(all(&inbox.link(2, quiet())), [send("a"), send("b")]);
    }

    fn leave() -> Order {
        Order::new(&Op::Leave {
            go_on: false,
            claude_ms: 5,
        })
    }

    #[test]
    fn a_host_is_told_to_leave_after_all_that_came_before() {
        let mut inbox = Inbox::default();
        for _ in 0..MAX_WAITING {
            inbox.give(send("a"));
        }
        inbox.leave(leave());
        let rx = inbox.link(1, quiet());
        let mut orders = all(&rx);
        assert_eq!(orders.len(), MAX_WAITING + 1);
        assert_eq!(orders.pop(), Some(leave()));
        // What it is not given stays for whoever writes it down.
        inbox.give(send("late"));
        assert!(!inbox.close());
        inbox.unlink(1, all(&rx), true);
        inbox.give(send("later"));
        assert!(inbox.close());
        assert_eq!(inbox.rest(), [send("late"), send("later")]);
        assert_eq!(inbox.rest(), []);
    }

    #[test]
    fn nothing_is_written_after_leave() {
        let mut c = Courier::new(false);
        c.take(send("a"));
        c.take(leave());
        c.take(send("b"));
        assert_eq!(c.next(1, BUSY), Some(send("a")));
        assert_eq!(c.next(1, BUSY), Some(leave()));
        assert_eq!(c.next(1, BUSY), None);
        assert_eq!(c.rest().collect::<Vec<_>>(), [send("b")]);
        // Nor does it wait for an upgrade; what does is given back.
        let mut c = Courier::new(true);
        assert_eq!(c.next(50_000, idle(0, true)).unwrap().kind, Kind::Upgrade);
        c.take(send("a"));
        c.take(leave());
        assert_eq!(c.next(50_001, idle(0, true)), Some(leave()));
        assert_eq!(c.next(90_000, idle(0, true)), None);
        assert_eq!(c.rest().collect::<Vec<_>>(), [send("a")]);
    }

    #[test]
    fn a_closed_link_is_noticed_and_the_queue_is_bounded() {
        let mut inbox = Inbox::default();
        drop(inbox.link(1, quiet()));
        for _ in 0..MAX_WAITING {
            assert_eq!(inbox.give(send("a")), Given::Waits);
        }
        assert_eq!(inbox.give(send("a")), Given::Full);
    }

    const BUSY: View = View {
        idle_since: None,
        quiet: false,
        owed: false,
    };

    fn idle(since: u64, quiet: bool) -> View {
        View {
            idle_since: Some(since),
            quiet,
            owed: false,
        }
    }

    #[test]
    fn an_older_host_is_asked_only_when_nothing_can_be_lost() {
        let upgrade = Order::new(&Op::Upgrade);
        let mut c = Courier::new(true);
        // In a turn everything goes as usual.
        c.take(send("during"));
        assert_eq!(c.next(10_000, BUSY), Some(send("during")));
        assert_eq!(c.next(10_001, BUSY), None);
        // The turn ended, the message has no echo: not yet.
        assert_eq!(c.next(20_000, idle(15_000, false)), None);
        // What was written last had no time to be read.
        c.take(answer("q"));
        assert_eq!(c.next(30_000, idle(15_000, true)), Some(answer("q")));
        assert_eq!(c.next(30_000 + QUIET_MS - 1, idle(15_000, true)), None);
        // An order comes before the question.
        c.take(send("b"));
        assert_eq!(c.next(40_000, idle(15_000, true)), Some(send("b")));
        assert_eq!(c.next(50_000, idle(41_000, true)), Some(upgrade));
        // Asked: messages stay here, also when a turn starts all the same.
        c.take(send("c"));
        c.take(answer("r"));
        c.take(Order::new(&Op::Interrupt));
        assert_eq!(c.next(50_001, idle(41_000, true)), Some(answer("r")));
        assert_eq!(c.next(50_002, BUSY).unwrap().kind, Kind::Interrupt);
        assert_eq!(c.next(90_000, BUSY), None);
        assert_eq!(c.next(90_000, idle(89_000, false)), None);
        assert!(c.pause().unwrap() < Duration::from_secs(1));
        // It goes: they are for the next one.
        assert_eq!(c.rest().collect::<Vec<_>>(), [send("c")]);
    }

    #[test]
    fn a_host_that_stays_gets_its_orders_and_is_asked_once() {
        let mut c = Courier::new(true);
        assert_eq!(c.next(10_000, idle(0, true)).unwrap().kind, Kind::Upgrade);
        c.take(send("a"));
        c.take(Order::new(&Op::Restart));
        assert_eq!(c.next(10_001, idle(0, true)), None);
        let later = 10_000 + UPGRADE_MS;
        assert_eq!(c.next(later, idle(0, true)), Some(send("a")));
        // It would stop its `claude` with what that has not taken.
        assert_eq!(c.next(later, BUSY), None);
        assert_eq!(
            c.next(90_000, idle(80_000, true)).unwrap().kind,
            Kind::Restart
        );
        assert_eq!(c.next(190_000, idle(80_000, true)), None);
        assert_eq!(c.pause(), None);
    }

    #[test]
    fn an_interrupt_does_not_overtake_the_message_it_is_for() {
        let interrupt = Order::new(&Op::Interrupt);
        let asked = || {
            let mut c = Courier::new(true);
            assert_eq!(c.next(10_000, idle(0, true)).unwrap().kind, Kind::Upgrade);
            c
        };
        let mut c = asked();
        // Nothing waits: there is nothing to keep it for.
        c.take(interrupt.clone());
        assert_eq!(c.next(10_001, idle(0, true)), Some(interrupt.clone()));
        c.take(send("a"));
        c.take(interrupt.clone());
        assert_eq!(c.next(10_002, idle(0, true)), None);
        // To the host that stays ...
        let later = 10_000 + UPGRADE_MS;
        assert_eq!(c.next(later, idle(0, true)), Some(send("a")));
        assert_eq!(c.next(later, idle(0, true)), Some(interrupt.clone()));
        // ... or to the one after it.
        let mut c = asked();
        c.take(send("a"));
        c.take(interrupt.clone());
        assert_eq!(c.next(10_001, idle(0, true)), None);
        assert_eq!(c.rest().collect::<Vec<_>>(), [send("a"), interrupt]);
    }

    #[test]
    fn a_host_that_refused_gets_its_orders_and_is_asked_again() {
        let mut c = Courier::new(true);
        assert_eq!(c.next(10_000, idle(0, true)).unwrap().kind, Kind::Upgrade);
        c.take(send("a"));
        c.refused(10_100);
        assert_eq!(c.next(10_101, idle(0, true)), Some(send("a")));
        assert_eq!(c.next(10_100 + REFUSED_MS - 1, idle(0, true)), None);
        let again = c.next(10_100 + REFUSED_MS, idle(0, true));
        assert_eq!(again.unwrap().kind, Kind::Upgrade);
    }

    #[test]
    fn a_host_of_this_build_gets_everything_in_order() {
        let mut c = Courier::new(false);
        let orders = [send("a"), Order::new(&Op::Restart), send("b"), answer("q")];
        orders.iter().for_each(|o| c.take(o.clone()));
        for order in orders {
            assert_eq!(c.next(1, BUSY), Some(order));
        }
        assert_eq!(c.next(100_000, idle(0, true)), None);
        assert_eq!(c.pause(), None);
    }

    #[test]
    fn an_answer_that_did_not_arrive_is_known_when_both_links_are_new() {
        let mut a = Answers::default();
        a.sent("q", 1, 2);
        a.sent("closed", 1, 2);
        a.forget("closed");
        // One link is that of before: it may still be on its way.
        assert!(a.of_before(1, 4).is_empty() && a.of_before(3, 2).is_empty());
        assert_eq!(a.of_before(3, 4), ["q"]);
        a.sent("q", 3, 4);
        assert!(a.of_before(3, 4).is_empty());
    }
}
