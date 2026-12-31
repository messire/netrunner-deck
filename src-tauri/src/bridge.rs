//! Deck's side of the bridge (`server/src/deck_server/bridge.rs`): a [`Link`]
//! is one bridge, and every connection to a server socket on its machine is
//! a channel inside it. This is the only way Deck connects to a server
//! (`lanes.rs` keeps the links). For Deck's own machine the bridge is that
//! same code running in a thread here ([`start_local`]); for another machine
//! it is `ssh host deck-server bridge` ([`start_process`]).
//!
//! A channel is opened by sending its `open` frame and the request right
//! after it, without waiting: one request costs one network round trip.
//! What travels in a channel is the server's own JSON-lines protocol.
//!
//! Which frame goes next, and how much may be on its way, is the bridge's own
//! `flow.rs`, the same in both directions. Nothing here sends anything twice.
//!
//! When a call has its reply, its channel is left ([`Channel::leave`]) and
//! whoever waited goes on at once. The bridge's closing frame, which tells how
//! long the call took there (ADR 0020), comes right behind: until then, and
//! [`TOLD_WITHIN`] at most, the link keeps the call's [`Split`] by its number.

use std::collections::HashMap;
use std::io::{self, BufRead, BufReader, Read, Write};
use std::net::IpAddr;
use std::process::{Child, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError};
use std::time::{Duration, Instant};

use deck_health::meter::Kept;
use serde_json::{json, Value};

pub use server::flow;
use server::flow::{Next, Outbox, Terms, Told, Waited};

use crate::health::Split;

/// The bridge itself, the same source as `deck-server bridge`.
#[allow(dead_code)]
#[path = "../../server/src/deck_server/bridge.rs"]
mod server;

/// What an ordinary channel may have on its way: as much as the lane.
const WINDOW: usize = flow::LANE;
/// The same for a stream: one batch of the node stream. What is more would
/// only be older states waiting in the bridge.
const STREAM_WINDOW: usize = 32 * 1024;

/// How long the times of an answered call are waited for, and of how many.
pub const TOLD_WITHIN: Duration = Duration::from_secs(2);
const TOLD_MOST: usize = 256;
/// How often the writer looks whether that time is over, while calls are open.
const LOOK: Duration = Duration::from_secs(1);

enum Msg {
    Data(Vec<u8>),
    /// The bridge closed it: what the request waited here, and what it tells.
    Close(Option<(Waited, Told)>),
    Failed(io::ErrorKind, String),
    Cancelled,
}

/// Why a bridge could not be started.
#[derive(Debug)]
pub enum StartError {
    /// The machine has no deck-server with a bridge (it ran and said so).
    NoBridge(String),
    /// `ssh` reached the machine and was not let in.
    SignIn(String),
    /// The bridge could not be run (no ssh, host down, …).
    Failed(io::Error),
}

/// Bytes of frames through a lane, over all its links.
#[derive(Default)]
pub struct Traffic {
    pub received: AtomicU64,
    pub sent: AtomicU64,
}

/// Ends a running call or stream from another thread: its channel closes and
/// it returns `HerdrError::Cancelled`. One handle may serve several of them.
#[derive(Clone, Default)]
pub struct Cancel(Arc<CancelState>);

#[derive(Default)]
struct CancelState {
    set: AtomicBool,
    channels: Mutex<HashMap<u64, Sender<Msg>>>,
}

impl Cancel {
    pub fn cancel(&self) {
        let mut channels = lock(&self.0.channels);
        self.0.set.store(true, Ordering::SeqCst);
        for (_, tx) in channels.drain() {
            let _ = tx.send(Msg::Cancelled);
        }
    }

    pub fn is_cancelled(&self) -> bool {
        self.0.set.load(Ordering::SeqCst)
    }

    /// Wake `tx` on [`Cancel::cancel`]; the number is for `unwatch`.
    fn watch(&self, tx: Sender<Msg>) -> u64 {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let n = NEXT.fetch_add(1, Ordering::Relaxed);
        let mut channels = lock(&self.0.channels);
        if self.is_cancelled() {
            let _ = tx.send(Msg::Cancelled);
        } else {
            channels.insert(n, tx);
        }
        n
    }

    fn unwatch(&self, n: u64) {
        lock(&self.0.channels).remove(&n);
    }
}

/// How a channel is opened.
#[derive(Clone, Copy, Default)]
pub struct Open<'a> {
    pub prio: u8,
    pub stream: bool,
    /// Reads fail with `TimedOut` after this; `None`: they wait forever.
    pub deadline: Option<Instant>,
    pub cancel: Option<&'a Cancel>,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

pub struct Link {
    /// The bridge process (`None`: the in-process bridge of this machine).
    child: Option<Mutex<Child>>,
    /// Frames to the bridge. Closing it ends the writer, which closes the
    /// bridge's input, which ends the bridge.
    out: Arc<Outbox>,
    channels: Mutex<HashMap<u64, Sender<Msg>>>,
    next: AtomicU64,
    alive: AtomicBool,
    /// The bridge gives and takes credit (its hello said so).
    flow: AtomicBool,
    /// Frames that came.
    frames: AtomicU64,
    traffic: Arc<Traffic>,
    /// The address over there that `ssh` came to, if the hello said so.
    local: OnceLock<IpAddr>,
    /// Answered calls whose times are to come. Locked after `channels`.
    kept: Mutex<Kept<(Waited, Arc<Split>)>>,
    /// Channels of calls, with those that are kept.
    calls: AtomicUsize,
    /// The bridge's outbox as its last closing frame told it, and when.
    there: Mutex<Option<(Told, Instant)>>,
}

impl Link {
    /// How many frames came so far. `None`: this bridge is of an older build,
    /// which says nothing while it takes a long request.
    pub fn frames(&self) -> Option<u64> {
        let tells = self.flow.load(Ordering::SeqCst);
        tells.then(|| self.frames.load(Ordering::SeqCst))
    }

    pub fn alive(&self) -> bool {
        self.alive.load(Ordering::SeqCst)
            && self
                .child
                .as_ref()
                .is_none_or(|c| matches!(lock(c).try_wait(), Ok(None)))
    }

    /// What this side has still to send, and has sent without credit.
    pub fn load(&self) -> flow::Load {
        self.out.load()
    }

    /// The same by priority, with what went through.
    pub fn queues(&self) -> flow::Queues {
        self.out.queues()
    }

    /// What the bridge last told of itself, and how long ago.
    pub fn there(&self) -> Option<(Told, Duration)> {
        lock(&self.there).map(|(told, at)| (told, at.elapsed()))
    }

    /// The address of the other machine this link came to.
    pub fn local(&self) -> Option<IpAddr> {
        self.local.get().copied()
    }

    /// Channels that are open now.
    pub fn open_channels(&self) -> usize {
        lock(&self.channels).len()
    }

    /// A new channel to `socket` on the bridge's host.
    pub fn open(self: &Arc<Self>, socket: &str, how: Open) -> io::Result<Channel> {
        if how.cancel.is_some_and(Cancel::is_cancelled) {
            return Err(cancelled());
        }
        let c = self.next.fetch_add(1, Ordering::Relaxed);
        let (tx, rx) = mpsc::channel();
        {
            // The reader clears the map after it has set `alive` to false.
            let mut channels = lock(&self.channels);
            if !self.alive.load(Ordering::SeqCst) {
                return Err(io::Error::new(io::ErrorKind::BrokenPipe, "bridge closed"));
            }
            channels.insert(c, tx.clone());
            if how.deadline.is_some() {
                self.calls.fetch_add(1, Ordering::SeqCst);
            }
        }
        let window = if how.stream { STREAM_WINDOW } else { WINDOW };
        // What Deck says is never a stream: a request goes whole.
        self.out.control(&json!({
            "c": c, "open": socket, "prio": how.prio, "window": window, "stream": how.stream,
        }));
        self.out.open(
            c,
            Terms {
                prio: how.prio,
                window: self.flow.load(Ordering::SeqCst).then_some(window),
                stream: false,
            },
        );
        Ok(Channel {
            link: self.clone(),
            c,
            rx,
            buf: Vec::new(),
            pos: 0,
            done: false,
            left: false,
            deadline: how.deadline,
            cancel: how.cancel.map(|cancel| (cancel.clone(), cancel.watch(tx))),
        })
    }

    /// Tell the bridge that `n` bytes of channel `c` were passed on.
    fn credit(&self, c: u64, n: usize) {
        if n > 0 && self.flow.load(Ordering::SeqCst) {
            self.out.control(&flow::credit(c, n));
        }
    }

    pub fn kill(&self) {
        self.alive.store(false, Ordering::SeqCst);
        self.out.close();
        if let Some(child) = &self.child {
            let mut child = lock(child);
            let _ = child.kill();
            let _ = child.wait();
        }
        self.end_channels();
    }

    /// The bridge is gone: every open channel reads its end.
    fn end_channels(&self) {
        for (_, tx) in lock(&self.channels).drain() {
            let _ = tx.send(Msg::Close(None));
        }
        let kept = lock(&self.kept).clear();
        self.calls.fetch_sub(kept.len(), Ordering::SeqCst);
        for (_, (_, split)) in kept {
            split.told(None);
        }
    }

    /// The bridge does not tell the times of these: their channels are closed.
    fn untold(&self, late: impl IntoIterator<Item = (u64, (Waited, Arc<Split>))>) {
        for (c, (_, split)) in late {
            self.calls.fetch_sub(1, Ordering::SeqCst);
            let close = json!({ "c": c, "close": true });
            self.out.cancel(c, Some(&close));
            split.told(None);
        }
    }

    /// Give up the calls whose times have not come by `now`.
    fn sweep(&self, now: Instant) {
        let late = lock(&self.kept).expired(now);
        self.untold(late);
    }

    /// One frame from the bridge.
    fn receive(&self, mut v: Value) {
        let Some(c) = v.get("c").and_then(Value::as_u64) else {
            return;
        };
        if let Some(n) = v.get("credit").and_then(Value::as_u64) {
            return self.out.credit(c, n as usize);
        }
        let mut channels = lock(&self.channels);
        if let Some(Value::String(d)) = v.get_mut("d").map(Value::take) {
            let size = d.len();
            let there = channels
                .get(&c)
                .is_some_and(|tx| tx.send(Msg::Data(d.into_bytes())).is_ok());
            if !there {
                self.credit(c, size);
            }
            return;
        }
        // All under this lock: whoever leaves the channel meanwhile finds what
        // was told either in it or not yet come.
        let told = Told::of(&v);
        let waited = self.out.waited(c);
        self.out.cancel(c, None);
        let mut kept = None;
        if let Some(tx) = channels.remove(&c) {
            let _ = tx.send(match v.get("err").and_then(Value::as_str) {
                Some(why) => {
                    let kind = v.get("kind").and_then(Value::as_str).unwrap_or("");
                    Msg::Failed(kind_of(kind), why.to_string())
                }
                None => Msg::Close(waited.zip(told)),
            });
        } else {
            kept = lock(&self.kept).take(c);
        }
        drop(channels);
        if let Some(told) = told {
            *lock(&self.there) = Some((told, Instant::now()));
        }
        if let Some((waited, split)) = kept {
            self.calls.fetch_sub(1, Ordering::SeqCst);
            split.told(told.map(|told| (waited, told)));
        }
    }
}

impl Drop for Link {
    fn drop(&mut self) {
        self.kill();
    }
}

fn kind_of(name: &str) -> io::ErrorKind {
    match name {
        "not_found" => io::ErrorKind::NotFound,
        "refused" => io::ErrorKind::ConnectionRefused,
        "denied" => io::ErrorKind::PermissionDenied,
        "too_big" => io::ErrorKind::InvalidData,
        _ => io::ErrorKind::Other,
    }
}

/// A link over `input` (to the bridge) and `output` (from it), and whether
/// the bridge has greeted within `timeout`.
fn link(
    child: Option<Child>,
    mut input: Box<dyn Write + Send>,
    output: impl Read + Send + 'static,
    name: &str,
    traffic: Arc<Traffic>,
    timeout: Duration,
) -> io::Result<(Arc<Link>, bool)> {
    let link = Arc::new(Link {
        child: child.map(Mutex::new),
        out: Arc::default(),
        channels: Mutex::default(),
        next: AtomicU64::new(1),
        alive: AtomicBool::new(true),
        flow: AtomicBool::new(false),
        frames: AtomicU64::new(0),
        traffic: traffic.clone(),
        local: OnceLock::new(),
        kept: Mutex::new(Kept::new(TOLD_WITHIN, TOLD_MOST)),
        calls: AtomicUsize::new(0),
        there: Mutex::default(),
    });
    let out = link.out.clone();
    let of = Arc::downgrade(&link);
    std::thread::Builder::new()
        .name(format!("deck-bridge-out:{name}"))
        .spawn(move || {
            loop {
                // Only while a call is open there may be times to give up on.
                let calls = of.upgrade().is_some_and(|link| {
                    link.sweep(Instant::now());
                    link.calls.load(Ordering::SeqCst) > 0
                });
                let line = match out.next_in(calls.then_some(LOOK)) {
                    Next::Frame(frame) => frame.line(),
                    Next::Nothing => continue,
                    Next::Closed => return,
                };
                let written = input
                    .write_all(line.as_bytes())
                    .and_then(|()| input.flush());
                if written.is_err() {
                    out.close();
                }
                traffic.sent.fetch_add(line.len() as u64, Ordering::Relaxed);
            }
        })?;
    let (hello_tx, hello_rx) = mpsc::channel::<bool>();
    let weak = Arc::downgrade(&link);
    std::thread::Builder::new()
        .name(format!("deck-bridge:{name}"))
        .spawn(move || read_frames(output, weak, hello_tx))?;
    let greeted = matches!(hello_rx.recv_timeout(timeout), Ok(true));
    Ok((link, greeted))
}

/// The bridge of Deck's own machine: the bridge code on a thread, talking
/// over two in-memory pipes exactly as it does over a process's stdio.
pub fn start_local(traffic: Arc<Traffic>, timeout: Duration) -> io::Result<Arc<Link>> {
    start_here(traffic, timeout, |input, output| {
        server::serve(input, output)
    })
}

fn start_here(
    traffic: Arc<Traffic>,
    timeout: Duration,
    serve: impl FnOnce(BufReader<io::PipeReader>, Box<dyn Write + Send>) -> io::Result<()>
        + Send
        + 'static,
) -> io::Result<Arc<Link>> {
    let (to_bridge_r, to_bridge_w) = io::pipe()?;
    let (from_bridge_r, from_bridge_w) = io::pipe()?;
    std::thread::Builder::new()
        .name("deck-bridge-local".into())
        .spawn(move || {
            if let Err(err) = serve(BufReader::new(to_bridge_r), Box::new(from_bridge_w)) {
                tracing::warn!(%err, "local bridge ended");
            }
        })?;
    let input = Box::new(to_bridge_w);
    let (link, greeted) = link(None, input, from_bridge_r, "this machine", traffic, timeout)?;
    if greeted {
        Ok(link)
    } else {
        link.kill();
        Err(io::Error::other("the local bridge did not start"))
    }
}

/// `ssh` got an answer from the machine, and it was no: trying again changes
/// nothing until the user does.
fn sign_in_refused(why: &str) -> bool {
    [
        "Permission denied",
        "Too many authentication failures",
        "Host key verification failed",
        "No supported authentication methods",
    ]
    .iter()
    .any(|said| why.contains(said))
}

/// Run `cmd` (a bridge on machine `name`) and wait for its hello.
pub fn start_process(
    mut cmd: std::process::Command,
    name: &str,
    traffic: Arc<Traffic>,
    timeout: Duration,
) -> Result<Arc<Link>, StartError> {
    cmd.stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = cmd.spawn().map_err(StartError::Failed)?;
    let stdin = child.stdin.take().expect("piped");
    let stdout = child.stdout.take().expect("piped");
    let stderr = child.stderr.take().expect("piped");
    let err_tail = Arc::new(Mutex::new(String::new()));
    {
        let tail = err_tail.clone();
        std::thread::Builder::new()
            .name("deck-bridge-stderr".into())
            .spawn(move || {
                for line in BufReader::new(stderr).lines().map_while(Result::ok) {
                    if !line.trim().is_empty() {
                        *lock(&tail) = line;
                    }
                }
            })
            .ok();
    }
    let (link, greeted) = link(Some(child), Box::new(stdin), stdout, name, traffic, timeout)
        .map_err(StartError::Failed)?;
    if greeted {
        return Ok(link);
    }
    // No hello: why? Give the process a moment to exit and say so.
    let status = {
        let mut waited = None;
        for _ in 0..20 {
            let exited = link
                .child
                .as_ref()
                .and_then(|c| lock(c).try_wait().ok().flatten());
            if let Some(s) = exited {
                waited = Some(s);
                break;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        waited
    };
    link.kill();
    std::thread::sleep(Duration::from_millis(50));
    let why = lock(&err_tail).clone();
    let what = |d: &str| {
        format!(
            "bridge on {name}: {}",
            if why.is_empty() { d } else { &why }
        )
    };
    match status.and_then(|s| s.code()) {
        Some(255) if sign_in_refused(&why) => Err(StartError::SignIn(what("ssh failed"))),
        // 255 is ssh's own failure (connect, auth, host key).
        Some(255) => Err(StartError::Failed(io::Error::new(
            io::ErrorKind::ConnectionRefused,
            what("ssh failed"),
        ))),
        Some(_) => Err(StartError::NoBridge(what(
            "no deck-server with a bridge there",
        ))),
        None => Err(StartError::Failed(io::Error::new(
            io::ErrorKind::TimedOut,
            what("no answer"),
        ))),
    }
}

/// The bridge's stdout: hello first, then frames for the channels. Waits for
/// nothing but the bridge: what a channel has not read yet is in its queue,
/// and no longer than its window.
fn read_frames(stdout: impl Read, link: std::sync::Weak<Link>, hello: Sender<bool>) {
    let mut reader = BufReader::new(stdout);
    let mut line = String::new();
    let mut greeted = false;
    loop {
        line.clear();
        match reader.read_line(&mut line) {
            Ok(0) | Err(_) => break,
            Ok(_) => {}
        }
        let Some(link) = link.upgrade() else {
            break;
        };
        link.frames.fetch_add(1, Ordering::SeqCst);
        link.traffic
            .received
            .fetch_add(line.len() as u64, Ordering::Relaxed);
        let Ok(v) = serde_json::from_str::<Value>(line.trim()) else {
            continue;
        };
        if greeted {
            link.receive(v);
        } else {
            greeted = v.get("bridge").is_some();
            let flow = v.get("flow").and_then(Value::as_u64).unwrap_or(0);
            link.flow.store(flow >= 1, Ordering::SeqCst);
            let local = v.get("local").and_then(Value::as_str);
            if let Some(local) = local.and_then(|at| at.parse().ok()) {
                let _ = link.local.set(local);
            }
            let _ = hello.send(greeted);
            if !greeted {
                break;
            }
        }
        // A bridge without frames sends whole replies.
        if line.capacity() > 1024 * 1024 {
            line = String::new();
        }
    }
    if !greeted {
        let _ = hello.send(false);
    }
    if let Some(link) = link.upgrade() {
        link.alive.store(false, Ordering::SeqCst);
        link.out.close();
        link.end_channels();
    }
}

/// One connection through the bridge: a byte stream like any other. Dropping
/// it closes the channel on both sides at once.
pub struct Channel {
    link: Arc<Link>,
    c: u64,
    rx: Receiver<Msg>,
    buf: Vec<u8>,
    pos: usize,
    done: bool,
    /// Its place in the link is given up already.
    left: bool,
    deadline: Option<Instant>,
    cancel: Option<(Cancel, u64)>,
}

impl Channel {
    fn wait(&self) -> io::Result<Msg> {
        let Some(deadline) = self.deadline else {
            return Ok(self.rx.recv().unwrap_or(Msg::Close(None)));
        };
        match self
            .rx
            .recv_timeout(deadline.saturating_duration_since(Instant::now()))
        {
            Ok(msg) => Ok(msg),
            Err(RecvTimeoutError::Disconnected) => Ok(Msg::Close(None)),
            Err(RecvTimeoutError::Timeout) => Err(io::Error::new(
                io::ErrorKind::TimedOut,
                "no reply through the bridge",
            )),
        }
    }
}

impl Read for Channel {
    fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
        while self.pos >= self.buf.len() {
            if self.done {
                return Ok(0);
            }
            if self.cancel.as_ref().is_some_and(|(c, _)| c.is_cancelled()) {
                return Err(cancelled());
            }
            match self.wait()? {
                Msg::Data(d) => {
                    self.buf = d;
                    self.pos = 0;
                }
                Msg::Close(_) => self.done = true,
                Msg::Failed(kind, why) => {
                    self.done = true;
                    return Err(io::Error::new(kind, why));
                }
                Msg::Cancelled => return Err(cancelled()),
            }
        }
        let n = out.len().min(self.buf.len() - self.pos);
        out[..n].copy_from_slice(&self.buf[self.pos..self.pos + n]);
        self.pos += n;
        if self.pos == self.buf.len() {
            self.link.credit(self.c, self.pos);
        }
        Ok(n)
    }
}

/// What a read or a wait ends with after [`Cancel::cancel`].
pub fn cancelled() -> io::Error {
    io::Error::new(io::ErrorKind::ConnectionAborted, "cancelled")
}

impl Write for Channel {
    /// Never waits: the link's writer sends it when the lane lets it.
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        match self.link.out.push(self.c, buf) {
            Some(_) => Ok(buf.len()),
            // It is over; why is in what there is to read.
            None if self.link.alive.load(Ordering::SeqCst) => Ok(buf.len()),
            None => Err(io::Error::new(io::ErrorKind::BrokenPipe, "bridge closed")),
        }
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl Channel {
    /// The call has its reply: the channel is given up at once, and `split`
    /// gets what the bridge tells of it.
    pub fn leave(mut self, split: Arc<Split>) {
        self.end(Some(split));
    }

    fn end(&mut self, split: Option<Arc<Split>>) {
        if std::mem::replace(&mut self.left, true) {
            return;
        }
        if let Some((cancel, n)) = self.cancel.take() {
            cancel.unwatch(n);
        }
        let link = &self.link;
        let call = self.deadline.is_some();
        let mut channels = lock(&link.channels);
        let open = channels.remove(&self.c).is_some();
        let mut over = None;
        if let (true, Some(split)) = (open, &split) {
            // (Under the lock of the channels, so its close finds one of the two.)
            let waited = link.out.waited(self.c).unwrap_or_default();
            let kept = (waited, split.clone());
            over = lock(&link.kept).put(self.c, kept, Instant::now());
        }
        drop(channels);
        link.untold(over);
        if call && !(open && split.is_some()) {
            link.calls.fetch_sub(1, Ordering::SeqCst);
        }
        if open && split.is_none() {
            let close = json!({ "c": self.c, "close": true });
            link.out.cancel(self.c, Some(&close));
            return;
        }
        // The bridge has said everything and counts what was not read.
        let mut told = None;
        let mut left = 0;
        for msg in self.rx.try_iter() {
            match msg {
                Msg::Data(d) => left += d.len(),
                Msg::Close(times) => told = times,
                Msg::Failed(..) | Msg::Cancelled => {}
            }
        }
        if self.pos < self.buf.len() {
            left += self.buf.len();
        }
        link.credit(self.c, left);
        if let Some(split) = split.filter(|_| !open) {
            split.told(told);
        }
    }
}

impl Drop for Channel {
    fn drop(&mut self) {
        self.end(None);
    }
}

/// A bridge whose sockets are made up, for the tests here and above.
#[cfg(test)]
pub mod fake {
    use super::*;
    use server::Conn;

    /// How long a socket waits for a request (the API's own 5 s, for a test).
    pub const REQUEST_TIME: Duration = Duration::from_millis(400);

    /// Halves of fake connections that are open, and requests that came, by socket.
    static OPEN: Mutex<Option<HashMap<String, usize>>> = Mutex::new(None);
    static CAME: Mutex<Option<HashMap<String, usize>>> = Mutex::new(None);

    fn count(of: &Mutex<Option<HashMap<String, usize>>>, socket: &str, more: isize) {
        let mut map = lock(of);
        let n = map
            .get_or_insert_with(HashMap::new)
            .entry(socket.into())
            .or_default();
        *n = n.saturating_add_signed(more);
    }

    /// What the server at a socket replies to a request, without the `id`.
    /// `None`: nothing.
    type Answer = Arc<dyn Fn(&Value) -> Option<Value> + Send + Sync>;
    static ANSWERS: Mutex<Option<HashMap<String, Answer>>> = Mutex::new(None);

    /// The server at `socket` is this from now on.
    pub fn answer(socket: &str, with: impl Fn(&Value) -> Option<Value> + Send + Sync + 'static) {
        let mut all = lock(&ANSWERS);
        let all = all.get_or_insert_with(HashMap::new);
        all.insert(socket.into(), Arc::new(with));
    }

    /// Each open half is a thread of the bridge.
    pub fn halves(socket: &str) -> usize {
        let map = lock(&OPEN);
        map.as_ref()
            .and_then(|m| m.get(socket).copied())
            .unwrap_or(0)
    }

    pub fn requests(socket: &str) -> usize {
        let map = lock(&CAME);
        map.as_ref()
            .and_then(|m| m.get(socket).copied())
            .unwrap_or(0)
    }

    struct Half<T>(T, String);
    impl<T> Half<T> {
        fn new(inner: T, socket: &str) -> Self {
            count(&OPEN, socket, 1);
            Half(inner, socket.into())
        }
    }
    impl<T> Drop for Half<T> {
        fn drop(&mut self) {
            count(&OPEN, &self.1, -1);
        }
    }
    impl<T: Read> Read for Half<T> {
        fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
            self.0.read(buf)
        }
    }

    /// Answers a request as its params say: `bytes` of text, after `wait` ms,
    /// `hang`, or `lines` and then nothing. `/quiet…` never says anything, and
    /// `/older…` does not know the pulse.
    struct Server {
        /// The whole request must be here by then, as at a real server.
        until: Instant,
        request: Vec<u8>,
        reply: Option<io::PipeWriter>,
    }
    impl Write for Half<Server> {
        fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
            if !self.0.request.ends_with(b"\n") && Instant::now() > self.0.until {
                self.0.reply = None;
                return Err(io::ErrorKind::BrokenPipe.into());
            }
            self.0.request.extend_from_slice(buf);
            if !buf.ends_with(b"\n") {
                return Ok(buf.len());
            }
            count(&CAME, &self.1, 1);
            let v: Value = serde_json::from_slice(&self.0.request).unwrap();
            let params = &v["params"];
            if params["hang"] == true || self.1.starts_with("/quiet") {
                return Ok(buf.len());
            }
            let Some(mut reply) = self.0.reply.take() else {
                return Ok(buf.len());
            };
            let answer = lock(&ANSWERS)
                .as_ref()
                .and_then(|m| m.get(&self.1).cloned());
            if let Some(answer) = answer {
                std::thread::spawn(move || {
                    if let Some(mut line) = answer(&v) {
                        line["id"] = v["id"].clone();
                        let _ = writeln!(reply, "{line}");
                    }
                });
                return Ok(buf.len());
            }
            let text = "\u{44f}".repeat(params["bytes"].as_u64().unwrap_or(0) as usize / 2);
            let request = self.0.request.len();
            let mut line = json!({ "id": v["id"], "result": { "text": text, "request": request } });
            if v["method"] == "deck.health.pulse" {
                line["result"]["b"] = json!([request, params["iface"]]);
                if self.1.starts_with("/older") {
                    let why = "invalid request: unknown variant `deck.health.pulse`";
                    line = json!({ "id": v["id"], "error": { "message": why } });
                }
            }
            let wait = Duration::from_millis(params["wait"].as_u64().unwrap_or(0));
            let keep = params["lines"].as_bool().unwrap_or(false);
            let socket = Half::new((), &self.1);
            std::thread::spawn(move || {
                std::thread::sleep(wait);
                let _ = writeln!(reply, "{line}");
                while keep && writeln!(reply, "{}", json!({ "event": "tick" })).is_ok() {
                    std::thread::sleep(Duration::from_millis(20));
                }
                drop(socket);
            });
            Ok(buf.len())
        }
        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    fn dial(socket: &str) -> io::Result<Conn> {
        if socket == "/nothing" {
            return Err(io::ErrorKind::NotFound.into());
        }
        let (reader, reply) = io::pipe()?;
        let server = Server {
            until: Instant::now() + REQUEST_TIME,
            request: Vec::new(),
            reply: Some(reply),
        };
        Ok(Conn {
            writer: Box::new(Half::new(server, socket)),
            reader: Box::new(Half::new(reader, socket)),
            stop: Box::new(|| {}),
        })
    }

    /// A link to a bridge with such sockets.
    pub fn link(traffic: Arc<Traffic>) -> Arc<Link> {
        slow_link(traffic, 0)
    }

    /// The same over a link that brings `rate` bytes a second (0: any).
    pub fn slow_link(traffic: Arc<Traffic>, rate: u64) -> Arc<Link> {
        start_here(traffic, Duration::from_secs(10), move |input, output| {
            let output: Box<dyn Write + Send> = match rate {
                0 => output,
                rate => Box::new(Slow(output, rate)),
            };
            server::serve_with(input, output, dial)
        })
        .unwrap()
    }

    /// The same, and nothing comes back while `deaf` is set.
    pub fn deaf_link(traffic: Arc<Traffic>, deaf: Arc<AtomicBool>) -> Arc<Link> {
        start_here(traffic, Duration::from_secs(10), move |input, output| {
            server::serve_with(input, Box::new(Deaf(output, deaf)), dial)
        })
        .unwrap()
    }

    struct Deaf(Box<dyn Write + Send>, Arc<AtomicBool>);
    impl Write for Deaf {
        fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
            while self.1.load(Ordering::SeqCst) {
                std::thread::sleep(Duration::from_millis(1));
            }
            self.0.write(buf)
        }
        fn flush(&mut self) -> io::Result<()> {
            self.0.flush()
        }
    }

    /// The same over a link of any width where everything arrives `late`, both
    /// ways; at most `rate` bytes a second go to the bridge (0: any).
    pub fn far_link(traffic: Arc<Traffic>, late: Duration, rate: u64) -> Arc<Link> {
        way_link(traffic, [late, late], rate)
    }

    /// The same, with what is on the way there and back late by its own time.
    pub fn way_link(traffic: Arc<Traffic>, late: [Duration; 2], rate: u64) -> Arc<Link> {
        start_here(traffic, Duration::from_secs(10), move |input, output| {
            let (there, to_bridge) = io::pipe()?;
            let (from_bridge, back) = io::pipe()?;
            let to_bridge: Box<dyn Write + Send> = match rate {
                0 => Box::new(to_bridge),
                rate => Box::new(Slow(Box::new(to_bridge), rate)),
            };
            delayed(input, to_bridge, late[0]);
            delayed(from_bridge, output, late[1]);
            server::serve_with(BufReader::new(there), Box::new(back), dial)
        })
        .unwrap()
    }

    /// Pass on what comes, each piece `late` after it came.
    fn delayed(
        mut from: impl Read + Send + 'static,
        mut to: Box<dyn Write + Send>,
        late: Duration,
    ) {
        let (tx, rx) = mpsc::channel::<(Instant, Vec<u8>)>();
        std::thread::spawn(move || {
            let mut buf = [0; 64 * 1024];
            while let Ok(n @ 1..) = from.read(&mut buf) {
                let _ = tx.send((Instant::now() + late, buf[..n].to_vec()));
            }
        });
        std::thread::spawn(move || {
            for (at, piece) in rx {
                std::thread::sleep(at.saturating_duration_since(Instant::now()));
                if to.write_all(&piece).is_err() {
                    return;
                }
            }
        });
    }

    /// A bridge of the build before calls told their times.
    pub fn older_link(traffic: Arc<Traffic>) -> Arc<Link> {
        start_here(traffic, Duration::from_secs(10), move |input, output| {
            server::serve_with(input, Box::new(Timeless(output)), dial)
        })
        .unwrap()
    }

    /// Gets a whole frame at a time.
    struct Timeless(Box<dyn Write + Send>);
    impl Write for Timeless {
        fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
            let mut v: Value = serde_json::from_slice(buf)?;
            v.as_object_mut().unwrap().remove("t");
            writeln!(self.0, "{v}")?;
            Ok(buf.len())
        }
        fn flush(&mut self) -> io::Result<()> {
            self.0.flush()
        }
    }

    /// A bridge that says which address `ssh` came to.
    pub fn placed_link(traffic: Arc<Traffic>) -> Arc<Link> {
        start_here(traffic, Duration::from_secs(10), move |input, output| {
            let local = "198.51.100.4".parse().ok();
            server::serve_at(input, output, dial, local)
        })
        .unwrap()
    }

    struct Slow(Box<dyn Write + Send>, u64);
    impl Write for Slow {
        fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
            std::thread::sleep(Duration::from_micros(buf.len() as u64 * 1_000_000 / self.1));
            self.0.write(buf)
        }
        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The tests that measure time do not run beside the one that starts some
    /// thousand threads: beside it a ping took over 700 ms on a Windows runner.
    static STORM: Mutex<()> = Mutex::new(());

    fn soon<'a>(prio: u8) -> Open<'a> {
        Open {
            prio,
            deadline: Some(Instant::now() + Duration::from_secs(20)),
            ..Open::default()
        }
    }

    fn ask(link: &Arc<Link>, socket: &str, params: Value, how: Open) -> io::Result<String> {
        let mut channel = link.open(socket, how)?;
        writeln!(channel, "{}", json!({ "id": 1, "params": params }))?;
        let mut line = String::new();
        BufReader::new(channel).read_line(&mut line)?;
        Ok(line)
    }

    fn settles(what: impl Fn() -> bool) -> bool {
        let began = Instant::now();
        while !what() && began.elapsed() < Duration::from_secs(10) {
            std::thread::sleep(Duration::from_millis(10));
        }
        what()
    }

    #[test]
    fn a_long_request_and_a_long_reply_come_whole() {
        let link = fake::link(Arc::default());
        let filler = "\u{20ac}".repeat(300_000);
        let params = json!({ "bytes": 2_000_000, "filler": filler });
        let sent = json!({ "id": 1, "params": params }).to_string().len() + 1;
        let line = ask(&link, "/long", params, soon(3)).unwrap();
        let v: Value = serde_json::from_str(&line).unwrap();
        assert_eq!(v["result"]["text"], "\u{44f}".repeat(1_000_000));
        assert_eq!(v["result"]["request"], sent);
        assert!(settles(|| link.load() == flow::Load::default()));
    }

    /// An attachment's piece takes many windows, and each a round trip: longer
    /// than a server waits for a request, on a link of any width.
    #[test]
    fn a_long_request_over_a_far_link_comes_whole() {
        let late = Duration::from_millis(40);
        let link = fake::far_link(Arc::default(), late, 0);
        let began = Instant::now();
        let params = json!({ "filler": "x".repeat(1_400_000) });
        let line = ask(&link, "/far", params, soon(1)).unwrap();
        assert!(line.contains("\"request\":1400"), "{line}");
        assert!(began.elapsed() > fake::REQUEST_TIME * 2);
        // A short one costs one round trip.
        let began = Instant::now();
        ask(&link, "/far", json!({}), soon(1)).unwrap();
        assert!(began.elapsed() < late * 10, "{:?}", began.elapsed());
        assert!(settles(|| link.load() == flow::Load::default()));
    }

    /// The server goes on after the reply and never hangs up: its channel does
    /// not stay for ever, and neither does what was measured.
    #[test]
    fn a_call_whose_times_do_not_come_is_closed_after_a_while() {
        let link = fake::link(Arc::default());
        let splits: Vec<_> = (0..5)
            .map(|_| {
                let mut channel = link.open("/goes-on", soon(1)).unwrap();
                let request = json!({ "id": 1, "params": { "lines": true } });
                writeln!(channel, "{request}").unwrap();
                let mut reader = BufReader::new(channel);
                reader.read_line(&mut String::new()).unwrap();
                let split = Arc::new(Split::new(Duration::ZERO));
                reader.into_inner().leave(split.clone());
                split
            })
            .collect();
        assert_eq!(link.open_channels(), 0);
        assert_eq!(lock(&link.kept).len(), 5);
        assert!(fake::halves("/goes-on") > 0);
        assert!(splits.iter().all(|split| !split.is_told()));
        assert!(settles(|| splits.iter().all(|split| split.is_told())));
        assert!(settles(|| fake::halves("/goes-on") == 0));
        assert!(lock(&link.kept).is_empty());
        assert_eq!(link.calls.load(Ordering::SeqCst), 0);
        assert!(settles(|| link.load() == flow::Load::default()));
        // Nor does it wait for one that is gone.
        let mut channel = link.open("/goes-on", soon(1)).unwrap();
        writeln!(
            channel,
            "{}",
            json!({ "id": 1, "params": { "lines": true } })
        )
        .unwrap();
        let mut reader = BufReader::new(channel);
        reader.read_line(&mut String::new()).unwrap();
        let split = Arc::new(Split::new(Duration::ZERO));
        reader.into_inner().leave(split.clone());
        link.kill();
        assert!(split.is_told() && lock(&link.kept).is_empty());
    }

    #[test]
    fn a_ping_passes_a_slow_upload() {
        let _calm = lock(&STORM);
        let link = fake::far_link(Arc::default(), Duration::from_millis(20), 400_000);
        let sending = {
            let link = link.clone();
            std::thread::spawn(move || {
                let params = json!({ "filler": "x".repeat(1_400_000) });
                ask(&link, "/upload", params, soon(3)).unwrap()
            })
        };
        std::thread::sleep(Duration::from_millis(500));
        for _ in 0..4 {
            let began = Instant::now();
            ask(&link, "/upload-ping", json!({}), soon(0)).unwrap();
            assert!(began.elapsed() < Duration::from_secs(1));
        }
        assert!(!sending.is_finished(), "the upload goes on meanwhile");
        assert!(sending.join().unwrap().contains("\"request\":1400"));
    }

    #[test]
    fn a_ping_passes_a_long_transfer() {
        let _calm = lock(&STORM);
        let link = fake::slow_link(Arc::default(), 1_000_000);
        let (tx, rx) = mpsc::channel();
        let loading = {
            let link = link.clone();
            std::thread::spawn(move || {
                let line = ask(&link, "/pass", json!({ "bytes": 4_000_000 }), soon(3));
                tx.send(()).unwrap();
                line.unwrap().len()
            })
        };
        std::thread::sleep(Duration::from_millis(200));
        for prio in [0, 1, 0, 1] {
            let began = Instant::now();
            ask(&link, "/pass", json!({}), soon(prio)).unwrap();
            assert!(began.elapsed() < Duration::from_millis(700), "{prio}");
        }
        assert!(rx.try_recv().is_err(), "the transfer goes on meanwhile");
        assert!(loading.join().unwrap() > 4_000_000);
    }

    #[test]
    fn a_thousand_calls_that_ran_out_leave_nothing() {
        let _calm = lock(&STORM);
        let link = fake::link(Arc::default());
        let work: Vec<_> = (0..20)
            .map(|_| {
                let link = link.clone();
                std::thread::spawn(move || {
                    for n in 0..50 {
                        let params = match n % 3 {
                            0 => json!({ "hang": true }),
                            1 => json!({ "bytes": 500_000 }),
                            _ => json!({ "hang": true, "filler": "x".repeat(100_000) }),
                        };
                        let how = Open {
                            prio: n % 5,
                            deadline: Some(Instant::now() + Duration::from_millis(2)),
                            ..Open::default()
                        };
                        let _ = ask(&link, "/thousand", params, how);
                    }
                })
            })
            .collect();
        work.into_iter().for_each(|w| w.join().unwrap());
        assert_eq!(link.open_channels(), 0);
        assert!(
            settles(|| fake::halves("/thousand") == 0),
            "{} threads left",
            fake::halves("/thousand")
        );
        assert_eq!(link.load(), flow::Load::default());
        // The whole lane is free for the next.
        let line = ask(&link, "/thousand", json!({ "bytes": 1_000_000 }), soon(3));
        assert!(line.unwrap().len() > 1_000_000);
    }

    #[test]
    fn cancel_ends_a_read_and_everything_after_it() {
        let link = fake::link(Arc::default());
        let cancel = Cancel::default();
        let from_outside = cancel.clone();
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(100));
            from_outside.cancel();
        });
        let how = Open {
            prio: 3,
            cancel: Some(&cancel),
            ..Open::default()
        };
        let began = Instant::now();
        let ended = ask(&link, "/cancel", json!({ "hang": true }), how);
        assert_eq!(ended.unwrap_err().to_string(), "cancelled");
        assert!(ask(&link, "/cancel", json!({}), how).is_err());
        assert!(began.elapsed() < Duration::from_secs(5));
        assert!(settles(|| fake::halves("/cancel") == 0));
    }

    #[test]
    fn a_link_that_ends_ends_its_channels() {
        let link = fake::link(Arc::default());
        let at = link.clone();
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(100));
            at.kill();
        });
        let line = ask(&link, "/ends", json!({ "hang": true }), Open::default());
        assert_eq!(line.unwrap(), "");
        assert!(!link.alive());
        assert!(link.open("/ends", Open::default()).is_err());
        assert!(settles(|| fake::halves("/ends") == 0));
    }

    /// `deck-server bridge` as it was before credit: whole lines, and frames
    /// it does not know are skipped.
    fn old_bridge(
        input: BufReader<io::PipeReader>,
        mut output: Box<dyn Write + Send>,
    ) -> io::Result<()> {
        writeln!(output, "{}", json!({ "bridge": 1 }))?;
        let mut asked = HashMap::<u64, String>::new();
        for line in input.lines() {
            let v: Value = serde_json::from_str(&line?)?;
            assert!(v.get("credit").is_none(), "credit to an old bridge");
            let c = v["c"].as_u64().unwrap();
            let Some(d) = v["d"].as_str() else { continue };
            let request = asked.entry(c).or_default();
            request.push_str(d);
            if d.ends_with('\n') {
                let reply = format!("{} {}\n", request.len(), "y".repeat(3_000_000));
                writeln!(output, "{}", json!({ "c": c, "d": reply }))?;
                writeln!(output, "{}", json!({ "c": c, "close": true }))?;
            }
        }
        Ok(())
    }

    #[test]
    fn an_old_bridge_has_no_limits_and_gets_no_credit() {
        let link = start_here(Arc::default(), Duration::from_secs(10), old_bridge).unwrap();
        let params = json!({ "filler": "x".repeat(500_000) });
        let sent = json!({ "id": 1, "params": params }).to_string().len() + 1;
        for _ in 0..3 {
            let line = ask(&link, "/old", params.clone(), soon(3)).unwrap();
            assert!(line.starts_with(&format!("{sent} y")));
            assert_eq!(line.len(), sent.to_string().len() + 3_000_002);
        }
        assert_eq!(link.load(), flow::Load::default());
    }

    #[test]
    fn only_a_refusal_is_a_refusal() {
        assert!(sign_in_refused(
            "dev@build-box.example.com: Permission denied (publickey)."
        ));
        assert!(!sign_in_refused(
            "ssh: connect to host build-box.example.com port 22: Connection timed out"
        ));
    }
}
