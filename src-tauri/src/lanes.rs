//! The bridges Deck keeps: two for another machine, one for its own
//! (ADR 0017, "Two lanes").
//!
//! * `talk`: what a person waits for. It uses the user's whole SSH
//!   configuration, a shared master connection included.
//! * `feed`: everything else, over a TCP connection of its own whatever that
//!   configuration says. While only `feed` is down its new channels go
//!   through `talk`, under the same limits, and it is dialled behind them: a
//!   machine that can be reached never looks as if it could not.
//!
//! Which one a method takes, and how urgent it is there, is [`lane_of`]. A
//! lane is dialled when somebody needs it, on a thread of its own: callers
//! wait for it no longer than they have time, and hold nothing another lane or
//! machine needs. After a break it is dialled again with growing pauses, or
//! at once when a person asks for something.

use std::collections::HashMap;
use std::hash::{BuildHasher, Hasher};
use std::io::{self, BufRead, BufReader, Write};
use std::sync::atomic::Ordering;
use std::sync::mpsc::{self, Receiver, RecvTimeoutError};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, OnceLock, PoisonError};
use std::time::{Duration, Instant};

use serde::Serialize;

use crate::bridge::{cancelled, Cancel, Channel, Link, Open, StartError, Traffic};
use crate::endpoint::Machine;

/// The first pause before a lane is dialled again; it doubles up to [`LONGEST_PAUSE`].
const PAUSE: Duration = Duration::from_millis(500);
const LONGEST_PAUSE: Duration = Duration::from_secs(30);
/// A link that lived this long was a good one: the pauses start anew.
const GOOD: Duration = Duration::from_secs(30);
/// `feed` was refused, not lost: asking again soon only annoys the machine.
const REFUSED_PAUSE: Duration = Duration::from_secs(600);
/// `talk` is silent for this long, twice, while `feed` answers: it is deaf.
const DEAF: Duration = Duration::from_secs(2);
/// How often a waiting call looks whether it was cancelled.
const GLANCE: Duration = Duration::from_millis(100);

/// How urgent a call is; the smaller the sooner.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Prio {
    /// Is it there, stop, the answer to a HOLD.
    P0,
    /// What a person started or waits for.
    P1,
    /// State and the chat on screen.
    P2,
    /// History, files, polls.
    P3,
    /// Archives and git.
    P4,
}

impl Prio {
    pub fn lane(self) -> Lane {
        if self <= Prio::P1 {
            Lane::Talk
        } else {
            Lane::Feed
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Lane {
    Talk,
    Feed,
}

/// What System Health asks (ADR 0020).
pub const HEALTH: &str = "deck.health.";

/// Where a method goes. What is not named here a person started. A few have
/// uses of both kinds (a page of a transcript): `herdr::call_with` takes the
/// priority from its caller.
pub fn lane_of(method: &str) -> (Lane, Prio) {
    let prio = match method {
        "ping"
        | "deck.health.pulse"
        | "deck.agent.interrupt"
        | "deck.agent.respond"
        | "deck.construct.hold.answer"
        | "deck.construct.approve"
        | "deck.task.hold.answer"
        | "deck.task.cancel" => Prio::P0,
        "deck.agent.node"
        | "deck.agent.chat"
        | "deck.agent.subscribe"
        | "deck.agent.list"
        | "events.subscribe"
        | "workspace.list"
        | "tab.list"
        | "pane.list"
        | "agent.list"
        | "deck.transcript.stat"
        | "deck.construct.list"
        | "deck.construct.node"
        | "deck.construct.nodes"
        | "deck.task.list"
        | "deck.task.holds" => Prio::P2,
        "deck.agent.attach"
        | "deck.agent.replies"
        | "deck.accounts.list"
        | "deck.accounts.autoswitch.get"
        // Deck asks for these over and over by itself.
        | "deck.server.info"
        | "plugin.log.list"
        | "deck.persona.list"
        | "deck.usage.report"
        | "deck.usage.detail"
        | "deck.usage.calls"
        | "deck.usage.bot"
        | "deck.usage.bots"
        // As long as an attachment.
        | "deck.transcript.part"
        | "deck.transfer.export.read"
        | "deck.transfer.import.write" => Prio::P3,
        // A pull and a delete are a person's, but git may work for minutes in
        // them: two would keep a chat of this machine from opening.
        "deck.uplink.sync" | "deck.uplink.fetch" | "deck.uplink.pulls" | "deck.uplink.pull" => {
            Prio::P4
        }
        "deck.archive.scan" | "deck.archive.excerpt" | "deck.archive.delete" => Prio::P4,
        // How a node is must never make it slower.
        _ if method.starts_with(HEALTH) => Prio::P4,
        _ => Prio::P1,
    };
    (prio.lane(), prio)
}

/// The two methods whose server writes without a deadline: they are read only
/// as fast as they travel.
pub fn is_stream(method: &str) -> bool {
    matches!(method, "deck.agent.node" | "deck.agent.chat")
}

/// What a caller of [`link`] is after.
#[derive(Clone, Copy)]
pub struct Need<'a> {
    pub method: &'a str,
    pub prio: Prio,
    pub deadline: Instant,
    pub cancel: Option<&'a Cancel>,
}

impl Need<'_> {
    /// A person is behind it, so a lane that is down is dialled at once. A ping
    /// and the terminal's picture are asked for by Deck itself, over and over;
    /// so is all of System Health.
    fn acts(&self) -> bool {
        self.prio <= Prio::P1
            && !matches!(self.method, "ping" | "pane.read")
            && !self.method.starts_with(HEALTH)
    }
}

/// How a lane is, for the server's card.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum LaneState {
    /// Nobody has needed it yet.
    Idle,
    Connecting,
    Up,
    /// Broken; it is dialled again after a pause.
    Down,
    /// `feed` only: it is down or not let in, its channels go through `talk`.
    ThroughTalk,
}

/// One lane as it is now. Counts only, nothing of what was said.
#[derive(Debug, Clone, Serialize)]
pub struct LaneInfo {
    /// `user@host[:port]`, or `this machine`.
    pub machine: String,
    pub lane: Lane,
    pub state: LaneState,
    /// Why it is down or goes through `talk`.
    pub error: Option<String>,
    /// How often it came up.
    pub connects: u32,
    pub channels: usize,
    /// Bytes of frames since Deck started.
    pub bytes_in: u64,
    pub bytes_out: u64,
    /// Sent by Deck and not confirmed yet.
    pub in_flight: usize,
    /// Waiting in Deck to be sent.
    pub queued: usize,
}

/// Brings a lane up; the tests put their own bridges here.
type Dial = Arc<dyn Fn(Lane, Arc<Traffic>) -> Result<Arc<Link>, StartError> + Send + Sync>;

#[derive(Default)]
struct State {
    link: Option<Arc<Link>>,
    up_at: Option<Instant>,
    dialling: bool,
    /// Breaks and failures in a row.
    tries: u32,
    /// Not dialled before this.
    next: Option<Instant>,
    failed: Option<(io::ErrorKind, String)>,
    /// `feed` only: its calls go to `talk` until it is up again.
    through_talk: bool,
    /// `feed` only: the machine said no to it, but not to `talk`.
    refused: bool,
    connects: u32,
    closed: bool,
}

impl State {
    fn error(&self) -> io::Error {
        match &self.failed {
            Some((kind, why)) => io::Error::new(*kind, why.clone()),
            None => io::Error::new(io::ErrorKind::NotConnected, "the bridge is closed"),
        }
    }

    fn pause(&mut self) {
        let most = PAUSE
            .saturating_mul(1 << self.tries.saturating_sub(1).min(10))
            .min(LONGEST_PAUSE);
        self.next = Some(Instant::now() + jitter(most));
    }
}

/// Anything up to `most`, evenly: many Decks of one broken link must not come
/// back in step.
fn jitter(most: Duration) -> Duration {
    let random = std::hash::RandomState::new().build_hasher().finish();
    most.mul_f64(random as f64 / u64::MAX as f64)
}

struct Way {
    lane: Lane,
    name: String,
    dial: Dial,
    state: Mutex<State>,
    changed: Condvar,
    traffic: Arc<Traffic>,
}

impl Way {
    fn new(lane: Lane, name: &str, dial: &Dial) -> Arc<Way> {
        Arc::new(Way {
            lane,
            name: name.to_string(),
            dial: dial.clone(),
            state: Mutex::default(),
            changed: Condvar::new(),
            traffic: Arc::default(),
        })
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The link when it is up. One that broke is taken out, for the dialler
    /// to put away, and the pause before the next begins.
    fn live(&self, state: &mut State) -> Result<Arc<Link>, Option<Arc<Link>>> {
        match state.link.take() {
            Some(link) if link.alive() => {
                state.link = Some(link.clone());
                Ok(link)
            }
            Some(broken) => {
                tracing::warn!(machine = %self.name, lane = ?self.lane, "bridge ended");
                let good = state.up_at.is_some_and(|at| at.elapsed() >= GOOD);
                state.tries = if good { 1 } else { state.tries + 1 };
                state.failed = Some((io::ErrorKind::NotConnected, "the bridge ended".into()));
                state.pause();
                Err(Some(broken))
            }
            None => Err(None),
        }
    }

    /// This lane's link; dialled when needed, waited for until the deadline.
    /// While a longer pause lasts, only a person's call does not get the last
    /// failure back at once.
    fn link(self: &Arc<Self>, need: Need, up: Option<&Arc<Way>>) -> io::Result<Arc<Link>> {
        let person = need.acts();
        let mut waited = false;
        let mut state = self.lock();
        loop {
            if state.closed {
                return Err(state.error());
            }
            let broken = match self.live(&mut state) {
                Ok(link) => return Ok(link),
                Err(broken) => broken,
            };
            if !state.dialling && waited && broken.is_none() {
                return Err(state.error());
            }
            if person && !waited {
                state.next = None;
                self.changed.notify_all();
            }
            if !state.dialling {
                let soon = Instant::now() + PAUSE;
                if state.next.is_some_and(|next| next > soon) {
                    let err = state.error();
                    drop(state);
                    return Err(err);
                }
                self.start(&mut state, broken, up.cloned());
            }
            waited = true;
            if need.cancel.is_some_and(Cancel::is_cancelled) {
                return Err(cancelled());
            }
            let left = need.deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return Err(io::ErrorKind::TimedOut.into());
            }
            (state, _) = self
                .changed
                .wait_timeout(state, left.min(GLANCE))
                .unwrap_or_else(PoisonError::into_inner);
        }
    }

    /// Dial on a thread of its own, after what is left of the pause. `talk`:
    /// the other lane, when this is `feed`.
    fn start(
        self: &Arc<Self>,
        state: &mut State,
        broken: Option<Arc<Link>>,
        talk: Option<Arc<Way>>,
    ) {
        let way = self.clone();
        state.dialling = true;
        let started = std::thread::Builder::new()
            .name(format!("deck-dial:{}", self.name))
            .spawn(move || {
                drop(broken);
                way.dial(talk);
            });
        if let Err(err) = started {
            state.dialling = false;
            state.failed = Some((err.kind(), err.to_string()));
        }
    }

    fn dial(&self, talk: Option<Arc<Way>>) {
        let mut state = self.lock();
        while let Some(next) = state.next.filter(|_| !state.closed) {
            let left = next.saturating_duration_since(Instant::now());
            if left.is_zero() {
                break;
            }
            (state, _) = self
                .changed
                .wait_timeout(state, left)
                .unwrap_or_else(PoisonError::into_inner);
        }
        let closed = state.closed;
        drop(state);
        if closed {
            return;
        }
        let result = (self.dial)(self.lane, self.traffic.clone());
        let talk_up = talk.is_some_and(|talk| talk.is_up());
        let mut state = self.lock();
        state.dialling = false;
        self.changed.notify_all();
        let err = match result {
            Ok(link) if state.closed => {
                drop(state);
                return link.kill();
            }
            Ok(link) => {
                tracing::info!(machine = %self.name, lane = ?self.lane, "bridge up");
                state.link = Some(link);
                state.up_at = Some(Instant::now());
                state.connects += 1;
                state.next = None;
                state.failed = None;
                state.through_talk = false;
                state.refused = false;
                return;
            }
            Err(err) => err,
        };
        state.tries += 1;
        state.pause();
        state.through_talk |= talk_up;
        state.refused = talk_up && matches!(err, StartError::SignIn(_));
        if state.refused {
            state.next = Some(Instant::now() + REFUSED_PAUSE);
        }
        let (kind, why) = match err {
            StartError::NoBridge(why) => (io::ErrorKind::Other, why),
            StartError::SignIn(why) => (io::ErrorKind::ConnectionRefused, why),
            StartError::Failed(err) => (err.kind(), err.to_string()),
        };
        tracing::warn!(machine = %self.name, lane = ?self.lane, %why, "no bridge");
        state.failed = Some((kind, why));
    }

    fn up(&self) -> Option<Arc<Link>> {
        self.lock().link.clone().filter(|link| link.alive())
    }

    fn is_up(&self) -> bool {
        self.up().is_some()
    }

    /// Is `feed` replaced by `talk` now? From its first failure on, as long as
    /// it is not up: it is dialled meanwhile, and nobody waits for that.
    fn replaced(self: &Arc<Self>, talk: &Arc<Way>) -> bool {
        let talk_up = talk.is_up();
        let mut state = self.lock();
        let Err(broken) = self.live(&mut state) else {
            return false;
        };
        state.through_talk |= state.failed.is_some() && talk_up;
        let replaced = state.through_talk;
        let near = Instant::now() + LONGEST_PAUSE;
        if replaced && !state.dialling && !state.closed && state.next.is_none_or(|n| n <= near) {
            self.start(&mut state, broken, Some(talk.clone()));
        } else {
            drop(state);
            drop(broken);
        }
        replaced
    }

    /// End the pause. A `feed` that was refused keeps its long one, unless
    /// the user asked for the machine itself (`all`).
    fn hurry(&self, all: bool) {
        let mut state = self.lock();
        if all || !state.refused {
            state.next = None;
            self.changed.notify_all();
        }
    }

    fn close(&self) {
        let link = {
            let mut state = self.lock();
            state.closed = true;
            state.failed = None;
            self.changed.notify_all();
            state.link.take()
        };
        if let Some(link) = link {
            link.kill();
        }
    }

    fn info(&self) -> LaneInfo {
        let state = self.lock();
        let link = state.link.as_ref().filter(|link| link.alive());
        let load = link.map(|link| link.load()).unwrap_or_default();
        LaneInfo {
            machine: self.name.clone(),
            lane: self.lane,
            state: if link.is_some() {
                LaneState::Up
            } else if state.through_talk {
                LaneState::ThroughTalk
            } else if state.dialling {
                LaneState::Connecting
            } else if state.link.is_some() || state.failed.is_some() {
                LaneState::Down
            } else {
                LaneState::Idle
            },
            error: state.failed.as_ref().map(|(_, why)| why.clone()),
            connects: state.connects,
            channels: link.map_or(0, |link| link.open_channels()),
            bytes_in: self.traffic.received.load(Ordering::Relaxed),
            bytes_out: self.traffic.sent.load(Ordering::Relaxed),
            in_flight: load.flying,
            queued: load.queued,
        }
    }
}

fn ping(link: &Arc<Link>, socket: &str, how: Open) -> io::Result<Channel> {
    let mut channel = link.open(socket, how)?;
    channel.write_all(b"{\"id\":\"deck:there\",\"method\":\"ping\",\"params\":{}}\n")?;
    Ok(channel)
}

fn answers(link: &Arc<Link>, socket: &str, how: Open) -> bool {
    let mut line = String::new();
    let read = ping(link, socket, how).and_then(|c| BufReader::new(c).read_line(&mut line));
    read.is_ok_and(|n| n > 0)
}

/// The lanes of one machine.
struct Ways {
    talk: Arc<Way>,
    /// `None` for this machine: nothing in it is slow enough to need two.
    feed: Option<Arc<Way>>,
}

impl Ways {
    fn new(name: &str, two: bool, dial: Dial) -> Ways {
        Ways {
            talk: Way::new(Lane::Talk, name, &dial),
            feed: two.then(|| Way::new(Lane::Feed, name, &dial)),
        }
    }

    fn link(&self, need: Need) -> io::Result<Arc<Link>> {
        let feed = self
            .feed
            .as_ref()
            .filter(|_| need.prio.lane() == Lane::Feed);
        let Some(feed) = feed else {
            if let Some(feed) = self.feed.as_ref().filter(|_| need.acts()) {
                feed.hurry(false);
            }
            return self.talk.link(need, None);
        };
        if feed.replaced(&self.talk) {
            return self.talk.link(need, None);
        }
        match feed.link(need, Some(&self.talk)) {
            Err(_) if feed.replaced(&self.talk) => self.talk.link(need, None),
            result => result,
        }
    }

    /// Runs `call`, which goes through `talk`, and says whether `talk` was ended
    /// meanwhile because it is deaf. After a cut TCP may wait half a minute
    /// before it tries one connection again, while the other goes on.
    fn watched<T>(
        &self,
        socket: &str,
        deadline: Instant,
        calm: Duration,
        call: impl FnOnce() -> T,
    ) -> (T, bool) {
        let Some(feed) = &self.feed else {
            return (call(), false);
        };
        let cancel = Cancel::default();
        let (done, over) = mpsc::channel::<()>();
        std::thread::scope(|threads| {
            let how = Open {
                prio: Prio::P0 as u8,
                deadline: Some(deadline),
                cancel: Some(&cancel),
                ..Open::default()
            };
            let watch = threads.spawn(move || self.end_if_deaf(feed, socket, how, calm, over));
            let result = call();
            drop(done);
            cancel.cancel();
            (result, watch.join().unwrap_or(false))
        })
    }

    fn end_if_deaf(
        &self,
        feed: &Way,
        socket: &str,
        how: Open,
        calm: Duration,
        over: Receiver<()>,
    ) -> bool {
        let still = |time| over.recv_timeout(time) == Err(RecvTimeoutError::Timeout);
        if !still(calm) {
            return false;
        }
        let (Some(talk), Some(feed)) = (self.talk.up(), feed.up()) else {
            return false;
        };
        // It may be a cut of both: this one waits until it is over.
        if !answers(&feed, socket, how) {
            return false;
        }
        // The same is asked of both, so a server that is slow is no reason.
        let heard = talk.frames();
        let Ok(_asked) = ping(&talk, socket, how) else {
            return false;
        };
        let began = Instant::now();
        if heard.is_none() || !answers(&feed, socket, how) {
            return false;
        }
        if !still(calm.max(began.elapsed() * 4)) || talk.frames() != heard {
            return false;
        }
        tracing::warn!(machine = %self.talk.name, "talk is deaf while feed answers: ended");
        talk.kill();
        true
    }

    fn each(&self) -> impl Iterator<Item = &Arc<Way>> {
        std::iter::once(&self.talk).chain(&self.feed)
    }

    fn close(&self) {
        self.each().for_each(|way| way.close());
    }
}

type Machines = Mutex<HashMap<Machine, Arc<Ways>>>;

fn machines() -> MutexGuard<'static, HashMap<Machine, Arc<Ways>>> {
    static MACHINES: OnceLock<Machines> = OnceLock::new();
    MACHINES
        .get_or_init(Default::default)
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
}

/// The link of `machine` for `need`, brought up when needed.
pub fn link(machine: &Machine, need: Need) -> io::Result<Arc<Link>> {
    ways_of(machine).link(need)
}

/// Runs `call`, a request to `socket` that goes through `talk`. `true`: `talk`
/// was deaf and is ended, so the call may not have got its answer.
pub fn watched<T>(
    machine: &Machine,
    socket: &str,
    deadline: Instant,
    call: impl FnOnce() -> T,
) -> (T, bool) {
    ways_of(machine).watched(socket, deadline, DEAF, call)
}

fn ways_of(machine: &Machine) -> Arc<Ways> {
    machines()
        .entry(machine.clone())
        .or_insert_with(|| {
            let at = machine.clone();
            let dial: Dial = Arc::new(move |lane, traffic| at.start_bridge(lane, traffic));
            Arc::new(Ways::new(&machine.name(), *machine != Machine::Local, dial))
        })
        .clone()
}

/// The user acts on `machine` (CONNECT, retry): no lane of it waits for the
/// rest of its pause.
pub fn hurry(machine: &Machine) {
    let ways = machines().get(machine).cloned();
    if let Some(ways) = ways {
        ways.each().for_each(|way| way.hurry(true));
    }
}

/// The other machines Deck has bridges to, or had and would dial again.
pub fn others() -> Vec<Machine> {
    let all = machines();
    let others = all.keys().filter(|m| **m != Machine::Local);
    others.cloned().collect()
}

/// Bridges nobody can get any more; they end with [`Parted::close`], which may
/// wait for ssh.
#[must_use]
pub struct Parted(Arc<Ways>);

impl Parted {
    /// Their open channels end, event streams too.
    pub fn close(self) {
        self.0.close();
    }
}

/// Take `machine`'s bridges away: who needs one from now on dials anew.
pub fn part(machine: &Machine) -> Option<Parted> {
    machines().remove(machine).map(Parted)
}

/// Stop `machine`'s bridges.
#[cfg(test)]
pub fn close(machine: &Machine) {
    if let Some(parted) = part(machine) {
        parted.close();
    }
}

/// Stop every bridge (Deck is exiting; the children would outlive it).
pub fn close_all() {
    let all: Vec<_> = machines().drain().map(|(_, ways)| ways).collect();
    for ways in all {
        ways.close();
    }
}

/// Every lane Deck has, `talk` before `feed` of each machine.
pub fn lanes() -> Vec<LaneInfo> {
    let mut all: Vec<_> = machines().values().cloned().collect();
    all.sort_by(|a, b| a.talk.name.cmp(&b.talk.name));
    all.iter()
        .flat_map(|ways| ways.each().map(|way| way.info()).collect::<Vec<_>>())
        .collect()
}

/// One lane, for what measures it.
pub struct LaneNow {
    pub lane: Lane,
    /// When it is up.
    pub link: Option<Arc<Link>>,
    pub connects: u32,
    /// Bytes of frames since Deck started.
    pub received: u64,
    pub sent: u64,
}

/// The lanes of `machine` as they are; none when Deck never had a bridge to it.
/// Nothing is dialled.
pub fn now(machine: &Machine) -> Vec<LaneNow> {
    let ways = machines().get(machine).cloned();
    let Some(ways) = ways else {
        return Vec::new();
    };
    let of = |way: &Arc<Way>| {
        let link = way.up();
        LaneNow {
            lane: way.lane,
            link,
            connects: way.lock().connects,
            received: way.traffic.received.load(Ordering::Relaxed),
            sent: way.traffic.sent.load(Ordering::Relaxed),
        }
    };
    ways.each().map(of).collect()
}

/// `talk` of `machine` if it is up. Nothing is dialled and no pause ends.
pub fn talk(machine: &Machine) -> Option<Arc<Link>> {
    let ways = machines().get(machine).cloned();
    ways?.talk.up()
}

/// Machines whose bridges are made up, for the tests of what is above.
#[cfg(test)]
pub fn pretend(machine: &Machine, dial: fn(Lane, Arc<Traffic>) -> Result<Arc<Link>, StartError>) {
    let ways = Ways::new(&machine.name(), *machine != Machine::Local, Arc::new(dial));
    machines().insert(machine.clone(), Arc::new(ways));
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bridge::{fake, Open};
    use std::sync::atomic::{AtomicBool, AtomicU32};

    fn need(method: &str, ms: u64) -> Need<'_> {
        Need {
            method,
            prio: lane_of(method).1,
            deadline: Instant::now() + Duration::from_millis(ms),
            cancel: None,
        }
    }

    fn down() -> StartError {
        StartError::Failed(io::Error::new(io::ErrorKind::ConnectionRefused, "down"))
    }

    #[test]
    fn every_method_has_a_lane() {
        for (method, prio) in [
            ("ping", Prio::P0),
            ("deck.agent.interrupt", Prio::P0),
            ("deck.agent.respond", Prio::P0),
            ("deck.construct.hold.answer", Prio::P0),
            ("deck.agent.send", Prio::P1),
            ("deck.agent.ask", Prio::P1),
            ("deck.agent.dir", Prio::P1),
            ("deck.agent.op", Prio::P1),
            ("deck.transcript.page", Prio::P1),
            ("deck.agent.node", Prio::P2),
            ("deck.agent.chat", Prio::P2),
            ("deck.agent.subscribe", Prio::P2),
            ("events.subscribe", Prio::P2),
            ("deck.construct.list", Prio::P2),
            ("deck.task.hold.answer", Prio::P0),
            ("deck.task.list", Prio::P2),
            ("deck.task.show", Prio::P1),
            ("deck.agent.attach", Prio::P3),
            ("deck.agent.replies", Prio::P3),
            ("deck.accounts.list", Prio::P3),
            ("deck.server.info", Prio::P3),
            ("deck.uplink.sync", Prio::P4),
            ("deck.uplink.pull", Prio::P4),
            ("plugin.log.list", Prio::P3),
            ("deck.transcript.part", Prio::P3),
            ("deck.archive.dir", Prio::P1),
            ("deck.archive.scan", Prio::P4),
            ("deck.archive.delete", Prio::P4),
            ("deck.health.pulse", Prio::P0),
            ("deck.health.read", Prio::P4),
            ("deck.health.detail", Prio::P4),
        ] {
            let lane = if prio <= Prio::P1 {
                Lane::Talk
            } else {
                Lane::Feed
            };
            assert_eq!(lane_of(method), (lane, prio), "{method}");
        }
        assert!(is_stream("deck.agent.node") && is_stream("deck.agent.chat"));
        assert!(!is_stream("deck.agent.subscribe") && !is_stream("events.subscribe"));
    }

    #[test]
    fn system_health_is_nobodys_act() {
        for (method, prio) in [
            ("deck.health.pulse", Prio::P0),
            ("deck.health.read", Prio::P1),
            ("ping", Prio::P0),
        ] {
            let need = Need {
                prio,
                ..need(method, 0)
            };
            assert!(!need.acts(), "{method}");
        }
        assert!(need("deck.agent.send", 0).acts());
    }

    #[test]
    fn this_machine_has_one_lane_and_another_two() {
        let dial: Dial = Arc::new(|_, traffic| Ok(fake::link(traffic)));
        let here = Ways::new("here", false, dial.clone());
        let a = here.link(need("ping", 5000)).unwrap();
        let b = here.link(need("deck.agent.node", 5000)).unwrap();
        assert!(Arc::ptr_eq(&a, &b));
        let there = Ways::new("there", true, dial);
        let a = there.link(need("ping", 5000)).unwrap();
        let b = there.link(need("deck.agent.node", 5000)).unwrap();
        assert!(!Arc::ptr_eq(&a, &b));
        let again = there.link(need("deck.accounts.list", 5000)).unwrap();
        assert!(Arc::ptr_eq(&b, &again));
        let info: Vec<_> = there.each().map(|way| way.info()).collect();
        assert_eq!((info[0].lane, info[0].state), (Lane::Talk, LaneState::Up));
        assert_eq!((info[1].lane, info[1].state), (Lane::Feed, LaneState::Up));
        assert!(info[0].bytes_in > 0);
        there.close();
        assert!(there.link(need("ping", 5000)).is_err());
    }

    /// As the calls of a while bring it up, for 5 s at most.
    fn feed_comes_up(ways: &Ways) -> bool {
        let feed = ways.feed.as_ref().unwrap();
        let began = Instant::now();
        while !feed.is_up() && began.elapsed() < Duration::from_secs(5) {
            let _ = ways.link(need("deck.agent.node", 0));
            std::thread::sleep(Duration::from_millis(10));
        }
        feed.is_up()
    }

    #[test]
    fn one_lane_breaks_and_the_other_goes_on() {
        let ways = Ways::new("m", true, Arc::new(|_, traffic| Ok(fake::link(traffic))));
        let talk = ways.link(need("ping", 5000)).unwrap();
        let feed = ways.link(need("deck.agent.node", 5000)).unwrap();
        feed.kill();
        assert!(talk.alive());
        assert!(Arc::ptr_eq(
            &talk,
            &ways.link(need("deck.agent.send", 0)).unwrap()
        ));
        // Who needs it does not wait for it; it comes back by itself.
        assert!(Arc::ptr_eq(
            &talk,
            &ways.link(need("deck.agent.node", 0)).unwrap()
        ));
        assert!(feed_comes_up(&ways));
        let next = ways.link(need("deck.agent.node", 0)).unwrap();
        assert!(!Arc::ptr_eq(&talk, &next) && !Arc::ptr_eq(&feed, &next));
        assert_eq!(ways.feed.as_ref().unwrap().info().connects, 2);
    }

    /// After a cut: the request arrives, the answer does not come.
    #[test]
    fn a_talk_that_is_deaf_while_feed_answers_is_ended() {
        let calm = Duration::from_millis(100);
        let deaf: [Arc<AtomicBool>; 2] = Default::default();
        let [talk_deaf, feed_deaf] = deaf.clone();
        let dialled = AtomicBool::new(false);
        let dial: Dial = Arc::new(move |lane, traffic| {
            Ok(match lane {
                Lane::Feed => fake::deaf_link(traffic, feed_deaf.clone()),
                Lane::Talk if dialled.swap(true, Ordering::SeqCst) => fake::link(traffic),
                Lane::Talk => fake::deaf_link(traffic, talk_deaf.clone()),
            })
        });
        let ways = Ways::new("m", true, dial);
        let talk = ways.link(need("ping", 5000)).unwrap();
        ways.link(need("deck.agent.node", 5000)).unwrap();
        let call = |socket: &str, ms: u64, params: &str| {
            let need = need("deck.agent.respond", ms);
            let how = Open {
                deadline: Some(need.deadline),
                ..Open::default()
            };
            ways.watched(socket, need.deadline, calm, || {
                let mut channel = ways.link(need)?.open(socket, how)?;
                writeln!(channel, "{{\"id\":1,\"params\":{params}}}")?;
                BufReader::new(channel).read_line(&mut String::new())
            })
        };
        let set = |talk: bool, feed: bool| {
            deaf[0].store(talk, Ordering::SeqCst);
            deaf[1].store(feed, Ordering::SeqCst);
        };
        let (answer, ended) = call("/fine", 5000, "{}");
        assert!(answer.unwrap() > 0 && !ended);
        // The server is slow with it, and both connections are fine.
        let (answer, ended) = call("/slow", 1000, "{\"hang\":true}");
        assert!(answer.is_err() && !ended && talk.alive());
        // The cut lasts: nothing says that one is worse than the other.
        set(true, true);
        let (answer, ended) = call("/cut", 1000, "{}");
        assert!(answer.is_err() && !ended && talk.alive());
        set(true, false);
        let began = Instant::now();
        let (answer, ended) = call("/deaf", 10_000, "{}");
        assert!(ended && !talk.alive() && began.elapsed() < Duration::from_secs(5));
        assert!(answer.map_or(true, |n| n == 0), "no answer came");
        // It is dialled anew, and the same request gets its answer.
        let (answer, ended) = call("/deaf", 5000, "{}");
        assert!(answer.unwrap() > 0 && !ended);
        set(false, false);
    }

    /// Not refused, only down: a call goes through `talk` from the first
    /// failure on, however long dialling takes, and none fails.
    #[test]
    fn a_feed_that_is_down_is_replaced_from_its_first_failure() {
        static DIALS: AtomicU32 = AtomicU32::new(0);
        static BACK: AtomicBool = AtomicBool::new(false);
        let ways = Ways::new(
            "m",
            true,
            Arc::new(|lane, traffic| {
                if lane == Lane::Talk || BACK.load(Ordering::SeqCst) {
                    return Ok(fake::link(traffic));
                }
                if DIALS.fetch_add(1, Ordering::SeqCst) > 0 {
                    std::thread::sleep(Duration::from_millis(300));
                }
                Err(down())
            }),
        );
        let talk = ways.link(need("ping", 5000)).unwrap();
        let feed = ways.feed.as_ref().unwrap();
        let began = Instant::now();
        while DIALS.load(Ordering::SeqCst) < 3 && began.elapsed() < Duration::from_secs(10) {
            let link = ways.link(need("deck.agent.node", 1000)).unwrap();
            assert!(Arc::ptr_eq(&talk, &link));
            assert_eq!(feed.info().state, LaneState::ThroughTalk);
            std::thread::sleep(Duration::from_millis(10));
        }
        // It was dialled again meanwhile, without a long pause.
        assert_eq!(DIALS.load(Ordering::SeqCst), 3);
        BACK.store(true, Ordering::SeqCst);
        ways.link(need("deck.agent.node", 0)).unwrap();
        // A person's call ends the pause.
        ways.link(need("deck.agent.send", 0)).unwrap();
        assert!(feed_comes_up(&ways));
        assert!(!Arc::ptr_eq(
            &talk,
            &ways.link(need("deck.agent.node", 0)).unwrap()
        ));
    }

    #[test]
    fn without_talk_a_feed_that_is_down_is_down() {
        let ways = Ways::new("m", true, Arc::new(|_, _| Err(down())));
        for _ in 0..3 {
            assert!(ways.link(need("deck.agent.node", 5000)).is_err());
        }
        let feed = ways.feed.as_ref().unwrap();
        assert_eq!(feed.info().state, LaneState::Down);
        assert_eq!(ways.talk.info().state, LaneState::Idle);
    }

    #[test]
    fn a_feed_that_is_not_let_in_goes_through_talk() {
        static DIALS: AtomicU32 = AtomicU32::new(0);
        static LET_IN: AtomicBool = AtomicBool::new(false);
        let ways = Ways::new(
            "m",
            true,
            Arc::new(|lane, traffic| {
                if lane == Lane::Talk || LET_IN.load(Ordering::SeqCst) {
                    return Ok(fake::link(traffic));
                }
                DIALS.fetch_add(1, Ordering::SeqCst);
                Err(StartError::SignIn("Permission denied".into()))
            }),
        );
        let talk = ways.link(need("ping", 5000)).unwrap();
        for _ in 0..20 {
            let feed = ways.link(need("deck.agent.node", 5000)).unwrap();
            assert!(Arc::ptr_eq(&talk, &feed));
        }
        let feed = ways.feed.as_ref().unwrap();
        assert_eq!(feed.info().state, LaneState::ThroughTalk);
        assert_eq!(feed.info().error.as_deref(), Some("Permission denied"));
        // A person's calls do not knock again; asking for the machine does.
        ways.link(need("deck.agent.send", 5000)).unwrap();
        ways.link(need("deck.agent.node", 5000)).unwrap();
        assert_eq!(DIALS.load(Ordering::SeqCst), 1);
        LET_IN.store(true, Ordering::SeqCst);
        feed.hurry(true);
        ways.link(need("deck.agent.node", 5000)).unwrap();
        assert!(feed_comes_up(&ways));
        assert_eq!(feed.info().state, LaneState::Up);
        assert!(!Arc::ptr_eq(
            &talk,
            &ways.link(need("deck.agent.node", 5000)).unwrap()
        ));
    }

    #[test]
    fn a_machine_that_is_down_fails_soon_and_a_person_dials_at_once() {
        static DIALS: AtomicU32 = AtomicU32::new(0);
        let ways = Ways::new(
            "m",
            true,
            Arc::new(|_, _| {
                DIALS.fetch_add(1, Ordering::SeqCst);
                Err(down())
            }),
        );
        let err = ways.link(need("ping", 5000)).err().unwrap();
        assert_eq!(err.to_string(), "down");
        let talk = &ways.talk;
        talk.lock().next = Some(Instant::now() + Duration::from_secs(20));
        for _ in 0..100 {
            assert!(ways.link(need("ping", 5000)).is_err());
        }
        assert_eq!(DIALS.load(Ordering::SeqCst), 1);
        assert_eq!(talk.info().state, LaneState::Down);
        assert!(ways.link(need("deck.agent.send", 5000)).is_err());
        assert_eq!(DIALS.load(Ordering::SeqCst), 2);
    }

    #[test]
    fn the_pause_doubles_to_its_longest() {
        let mut state = State::default();
        for (tries, most) in [(1, 500), (2, 1000), (4, 4000), (7, 30_000), (60, 30_000)] {
            state.tries = tries;
            let mut longest = Duration::ZERO;
            for _ in 0..300 {
                let now = Instant::now();
                state.pause();
                longest = longest.max(state.next.unwrap() - now);
            }
            let most = Duration::from_millis(most);
            assert!(longest <= most + Duration::from_millis(50));
            assert!(longest > most / 2, "{longest:?} of {most:?}");
        }
    }

    #[test]
    fn a_machine_that_does_not_answer_holds_no_other() {
        fn stuck(_: Lane, _: Arc<Traffic>) -> Result<Arc<Link>, StartError> {
            std::thread::sleep(Duration::from_secs(3));
            Err(down())
        }
        let machine = |host: &str| {
            Machine::Ssh(crate::endpoint::SshHost::from_fields("dev", host, 22).unwrap())
        };
        let (a, b) = (machine("a.example.com"), machine("b.example.com"));
        pretend(&a, stuck);
        pretend(&b, |_, traffic| Ok(fake::link(traffic)));
        let began = Instant::now();
        let late: Vec<_> = (0..4)
            .map(|_| {
                let a = a.clone();
                std::thread::spawn(move || link(&a, need("ping", 300)).err().unwrap().kind())
            })
            .collect();
        for method in ["ping", "deck.agent.node"] {
            let link = link(&b, need(method, 2000)).unwrap();
            link.open("/b", Open::default()).unwrap();
        }
        assert!(began.elapsed() < Duration::from_secs(1));
        for l in late {
            assert_eq!(l.join().unwrap(), io::ErrorKind::TimedOut);
        }
        // Nobody waits for the dialling any more, nor does closing.
        close(&a);
        assert!(began.elapsed() < Duration::from_secs(2));
        assert!(lanes()
            .iter()
            .any(|l| l.machine == b.name() && l.state == LaneState::Up));
        close(&b);
    }
}
