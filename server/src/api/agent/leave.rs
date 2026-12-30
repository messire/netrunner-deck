//! The orderly stop of the server (ADR 0017). Its panes end with it, so every
//! host is asked first to end its `claude` and to leave what it has to the
//! pane's next host (`deck_agent::handover`): it says when it has, and goes
//! once the session is saved. (A live handover keeps the hosts: not this.)

use std::collections::{HashMap, HashSet};
use std::sync::Condvar;
use std::time::Instant;

use deck_agent::handover::{self, Left};

use super::*;

/// How long hosts are waited for: all of them, and after the last one that was
/// ready.
const ALL: Duration = Duration::from_secs(60);
const NEXT: Duration = Duration::from_secs(10);
/// Everything together when the machine goes down.
const MACHINE: Duration = Duration::from_secs(3);
/// So long hosts have to go after the session is saved, and connections to
/// give back what they did not send.
const GO: Duration = Duration::from_secs(3);
const GIVE_BACK: Duration = Duration::from_secs(2);

/// Set and read under the registry's lock.
static LEAVING: AtomicBool = AtomicBool::new(false);
static STOP: OnceLock<Mutex<Stop>> = OnceLock::new();
static CHANGED: Condvar = Condvar::new();

#[derive(Debug, Default)]
struct Stop {
    /// The machine goes down.
    machine: bool,
    /// The hosts that were asked, by pane: their epochs.
    asked: HashMap<String, String>,
    ready: HashSet<String>,
    saved: bool,
    /// Those that know it.
    going: HashSet<String>,
}

impl Stop {
    fn late(&self) -> impl Iterator<Item = &String> {
        self.asked.keys().filter(|p| !self.ready.contains(*p))
    }

    /// What a host is told that says it is ready.
    fn is_ready(&mut self, pane_id: &str) -> Value {
        self.ready.insert(pane_id.to_string());
        if self.saved {
            self.going.insert(pane_id.to_string());
        }
        // Some fifty of them a second, whatever their number.
        let again = (self.asked.len() as u64 * 20).clamp(250, 2_000);
        json!({ "saved": self.saved, "again_ms": again })
    }
}

fn stop() -> std::sync::MutexGuard<'static, Stop> {
    let stop = STOP.get_or_init(Default::default);
    stop.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Nothing new is begun: agents take no orders any more.
pub(super) fn is_on() -> bool {
    LEAVING.load(Ordering::Relaxed)
}

pub(super) fn refused() -> (&'static str, String) {
    ("agent_unavailable", "deck-server is being stopped".into())
}

/// Asks a host that is connected, if it knows how to leave.
pub(super) fn ask(pane_id: &str, agent: &mut Agent) {
    if !agent.leaves || !agent.inbox.is_linked() {
        return;
    }
    let mut stop = stop();
    let claude_ms = if stop.machine { 1_500 } else { 5_000 };
    stop.asked.insert(pane_id.to_string(), agent.epoch.clone());
    agent.inbox.leave(Order::new(&Op::Leave {
        go_on: agent.owed.continue_pending,
        claude_ms,
    }));
}

/// `deck.agent.left`: the host's `claude` ended, and what it had is written.
pub(super) fn left(pane_id: &str, epoch: Option<&str>) -> Reply {
    if !is_on() {
        // Before an update this is how a server says that it hands over (`update_guard`).
        return Err((
            "not_leaving",
            deck_accounts::update_guard::NOT_LEAVING.into(),
        ));
    }
    let mut stop = stop();
    if stop.asked.get(pane_id).map(String::as_str) != epoch {
        return Err((SUPERSEDED, "a newer host runs this pane".into()));
    }
    let reply = stop.is_ready(pane_id);
    CHANGED.notify_all();
    Ok(reply)
}

/// Has every host leave what it has. `machine`: it goes down.
pub(crate) fn hosts(machine: bool) {
    let begun = Instant::now();
    {
        let mut reg = registry();
        stop().machine = machine;
        LEAVING.store(true, Ordering::Relaxed);
        for (pane, agent) in reg.iter_mut().filter(|(_, a)| !a.epoch.is_empty()) {
            ask(pane, agent);
        }
    }
    let (all, next) = if machine {
        (MACHINE, MACHINE)
    } else {
        (ALL, NEXT)
    };
    let (mut ready, mut last) = (0, begun);
    loop {
        let late: Vec<String> = stop().late().cloned().collect();
        // One that ended without a word is not waited for.
        let late: Vec<String> = {
            let reg = registry();
            let there = |a: &Agent| a.host_connected || a.inbox.is_linked();
            (late.into_iter())
                .filter(|p| reg.get(p).is_some_and(there))
                .collect()
        };
        let now = stop();
        if now.ready.len() > ready {
            (ready, last) = (now.ready.len(), Instant::now());
        }
        let over = begun.elapsed() >= all || last.elapsed() >= next;
        if late.is_empty() || over {
            let took_ms = begun.elapsed().as_millis() as u64;
            tracing::info!(ready, took_ms, "agent hosts are ready to go");
            if !late.is_empty() {
                tracing::warn!(?late, "agent hosts did not leave what they have in time");
            }
            return;
        }
        let _ = CHANGED.wait_timeout(now, Duration::from_millis(100));
    }
}

/// The session is saved: the hosts can go, and are given a moment to.
pub(crate) fn saved() {
    if !is_on() {
        return;
    }
    // What they told is on disk before they go.
    crate::api::orchestra::flush();
    let begun = Instant::now();
    let mut now = stop();
    now.saved = true;
    let within = if now.machine { GO / 6 } else { GO };
    while now.going.len() < now.ready.len() && begun.elapsed() < within {
        now = CHANGED
            .wait_timeout(now, Duration::from_millis(100))
            .unwrap_or_else(PoisonError::into_inner)
            .0;
    }
}

/// The panes' processes have ended: orders that none of them was given are
/// left to the next ones, too.
pub(crate) fn orders() {
    if !is_on() {
        return;
    }
    let begun = Instant::now();
    // (Each is let go at the first look, whether the others have ended or not.)
    let all_ended = || {
        let mut reg = registry();
        let open = reg.values_mut().map(|a| a.inbox.close());
        open.fold(true, |all, ended| all & ended)
    };
    while !all_ended() && begun.elapsed() < GIVE_BACK {
        std::thread::sleep(Duration::from_millis(20));
    }
    for (pane, agent) in registry().iter_mut() {
        let orders = agent.inbox.rest();
        let file = handover::file(&crate::api::socket_path(), pane);
        let session = agent.tracker.session_id.clone();
        let Some(left) = with_orders(handover::look(&file), session, &orders, now_ms()) else {
            continue;
        };
        tracing::info!(pane = %pane, count = left.messages.len(), "messages left for the next host");
        if let Err(err) = handover::leave(&file, &left, false) {
            tracing::warn!(pane = %pane, %err, "orders of an agent are lost");
        }
    }
}

/// `left` by the pane's host (if any), with orders it never read; `None` if
/// there is nothing to add.
fn with_orders(
    left: Option<Left>,
    session: Option<String>,
    orders: &[Order],
    at_ms: u64,
) -> Option<Left> {
    let orders: Vec<&Order> = (orders.iter())
        .filter(|o| match o.kind {
            OrderKind::Lasting => true,
            // For what was sent before it.
            OrderKind::Interrupt => true,
            _ => false,
        })
        .collect();
    let lasting = orders.iter().any(|o| o.kind == OrderKind::Lasting);
    if !lasting && (orders.is_empty() || left.is_none()) {
        return None;
    }
    let mut left = left.unwrap_or_else(|| {
        let session = session.unwrap_or_default();
        let id = std::slice::from_ref(&session);
        let exists = !session.is_empty() && !crate::api::transcript::holds(&session, id).is_empty();
        Left {
            exists,
            at_ms,
            session,
            ..Left::default()
        }
    });
    for order in orders {
        left.order(order);
    }
    Some(left)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn order(method: &str, params: Value) -> Order {
        Order::new(&Op::from_request(method, &params).unwrap())
    }

    #[test]
    fn a_host_goes_once_the_session_is_saved() {
        let mut stop = Stop::default();
        stop.asked.insert("a".into(), "1-1".into());
        stop.asked.insert("b".into(), "1-2".into());
        assert_eq!(stop.is_ready("a")["saved"], false);
        assert_eq!(stop.late().collect::<Vec<_>>(), ["b"]);
        assert!(stop.going.is_empty());
        stop.saved = true;
        let reply = stop.is_ready("a");
        assert_eq!(reply["saved"], true);
        assert_eq!(reply["again_ms"], 250);
        assert!(stop.going.contains("a"));
    }

    #[test]
    fn orders_come_after_what_the_host_left() {
        let send = |text: &str| order("send", json!({ "text": text }));
        let nothing = [order("interrupt", json!({})), order("restart", json!({}))];
        assert_eq!(with_orders(None, Some("s".into()), &nothing, 5), None);
        let first = with_orders(None, Some("s".into()), &[send("a")], 5).unwrap();
        assert_eq!((first.session.as_str(), first.exists), ("s", false));
        let both = with_orders(Some(first), None, &[send("b")], 9).unwrap();
        assert_eq!(both.at_ms, 5);
        assert!(both.messages[0].line.contains("\"a\""));
        assert!(both.messages[1].line.contains("\"b\""));
    }
}
