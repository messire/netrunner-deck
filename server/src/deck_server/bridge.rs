//! `deck-server bridge`: many API connections over one stdin/stdout pair.
//!
//! This is the one way Netrunner Deck connects to any server, on its own
//! machine or another one. Deck runs a bridge per machine (for its own
//! machine this code inside Deck, see [`serve`]; for another one
//! `ssh host deck-server bridge`) and opens every
//! API connection as a channel inside it. Each channel is a plain connection
//! to an API socket on the bridge's machine (deck-server's, or any Herdr's),
//! so what flows through it is the server's own JSON-lines protocol,
//! untouched; the bridge adds only the framing. Opening a socket is instant,
//! so one request costs one round trip to the bridge.
//!
//! Framing: one JSON object per line in both directions.
//!
//! * Deck → bridge: `{"c":N,"open":"<socket path>","prio":0..4,"window":bytes,
//!   "stream":bool}`, `{"c":N,"d":"text"}` (bytes for the socket),
//!   `{"c":N,"credit":bytes}`, `{"c":N,"close":true}`.
//! * bridge → Deck: `{"bridge":1,"flow":1,"local":"<ip>"}` once at start (so
//!   Deck knows the bridge is there and what it can do; `local` is the address
//!   of this machine that `ssh` came to), `{"c":N,"d":"text"}` (what the
//!   socket sent), `{"c":N,"credit":bytes}`,
//!   `{"c":N,"close":true,"t":[serve_us,out_us,credit_us,queued_bytes,oldest_ms]}`
//!   (the socket closed; `t` for a call only, ADR 0020), `{"c":N,"err":"…","kind":"not_found|refused|denied|busy|
//!   too_big|other"}` (open failed, or the reply is too long).
//!
//! `credit` says how many bytes of `d` were passed on; which frame goes next
//! and how many may be on their way is `flow.rs`. A Deck that opens a channel
//! without `window` knows no credit: it gets none and has no limits.
//!
//! The loop that reads stdin waits for nothing else: a channel connects and
//! writes on a thread of its own and is read on another one.
//!
//! The socket is opened only when the whole request line is here: a server
//! gives a request 5 s from accept, and a long one takes many round trips.
//!
//! The socket path is the server's `herdr.sock` path; on Windows the bridge
//! opens it as the named pipe `\\.\pipe\<path>`, as Herdr names it.
//!
//! One name is not a socket: `deck:machine` is the bridge itself, answering
//! the machine's own work for Deck — clone, GitHub sign-in, COPY TO / MOVE
//! TO (`deck_accounts::machine`) — so a machine with only Herdr can do it
//! too, over this same connection, without Herdr knowing.
//!
//! The bridge ends when stdin closes (Deck or ssh went away); its channels close.

use std::collections::{HashMap, VecDeque};
use std::io::{self, BufRead, Read, Write};
use std::net::IpAddr;
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::time::Instant;

use serde_json::{json, Value};

#[path = "flow.rs"]
pub mod flow;

use flow::{Outbox, Terms};

/// The most of a reply that may wait for a slow link, and of a request that
/// may gather here (the server takes no longer one). The largest reply is a
/// `deck.transcript.read` of 4 MB, up to twice that as JSON.
const LONGEST: usize = 16 * 1024 * 1024;

fn kind_name(err: &io::Error) -> &'static str {
    // ERROR_PIPE_BUSY: every instance of the server's pipe is taken.
    if cfg!(windows) && err.raw_os_error() == Some(231) {
        return "busy";
    }
    match err.kind() {
        io::ErrorKind::NotFound => "not_found",
        io::ErrorKind::ConnectionRefused => "refused",
        io::ErrorKind::PermissionDenied => "denied",
        _ => "other",
    }
}

/// One parsed frame from Deck.
#[derive(Debug, PartialEq)]
enum Frame {
    Open(u64, String, Terms),
    Data(u64, String),
    Credit(u64, usize),
    Close(u64),
    Bad,
}

fn parse(line: &str) -> Frame {
    let Ok(mut v) = serde_json::from_str::<Value>(line.trim()) else {
        return Frame::Bad;
    };
    let Some(c) = v.get("c").and_then(Value::as_u64) else {
        return Frame::Bad;
    };
    let number = |key: &str| v.get(key).and_then(Value::as_u64);
    if let Some(path) = v.get("open").and_then(Value::as_str) {
        let terms = Terms {
            prio: number("prio").map_or(1, |p| p.min(4) as u8),
            window: number("window").map(|w| (w as usize).clamp(4, flow::LANE)),
            stream: v.get("stream").and_then(Value::as_bool).unwrap_or(false),
        };
        return Frame::Open(c, path.to_string(), terms);
    }
    if let Some(n) = number("credit") {
        return Frame::Credit(c, n as usize);
    }
    if let Some(Value::String(d)) = v.get_mut("d").map(Value::take) {
        return Frame::Data(c, d);
    }
    if v.get("close").is_some() {
        return Frame::Close(c);
    }
    Frame::Bad
}

/// Ends a connection from another thread, so that its reads and writes return.
pub type Stop = Box<dyn Fn() + Send>;

/// A connection to a local API socket.
pub struct Conn {
    pub writer: Box<dyn Write + Send>,
    pub reader: Box<dyn Read + Send>,
    pub stop: Stop,
}

#[cfg(unix)]
fn connect(path: &str) -> io::Result<Conn> {
    use std::os::unix::net::UnixStream;
    let stream = UnixStream::connect(path)?;
    let reader = stream.try_clone()?;
    let stop = stream.try_clone()?;
    Ok(Conn {
        writer: Box::new(stream),
        reader: Box::new(reader),
        stop: Box::new(move || {
            let _ = stop.shutdown(std::net::Shutdown::Both);
        }),
    })
}

/// The server's pipe, opened. Another client may have just taken the last
/// instance of it: then the next one comes in a moment.
#[cfg(windows)]
pub(crate) fn open_pipe(path: &str) -> io::Result<std::fs::File> {
    let name = format!(r"\\.\pipe\{path}");
    let mut tries = 0;
    loop {
        match std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .open(&name)
        {
            // ERROR_PIPE_BUSY: the server has not put up its next instance yet.
            Err(err) if err.raw_os_error() == Some(231) && tries < 40 => {
                tries += 1;
                std::thread::sleep(std::time::Duration::from_millis(25));
            }
            other => break other,
        }
    }
}

#[cfg(windows)]
fn connect(path: &str) -> io::Result<Conn> {
    let pipe = open_pipe(path)?;
    let reader = pipe.try_clone()?;
    Ok(Conn {
        writer: Box::new(pipe),
        reader: Box::new(reader),
        // A blocked read on a pipe handle cannot be interrupted from here;
        // the pump finds its channel gone after its next read and drops the pipe.
        stop: Box::new(|| {}),
    })
}

/// The `deck:machine` channel: each request line is answered by
/// `deck_accounts::machine` on a thread of its own (a long one only starts
/// a job), the reply comes back on the channel like a socket's.
fn machine_conn() -> io::Result<Conn> {
    let (reader, writer) = io::pipe()?;
    struct Lines {
        buf: Vec<u8>,
        out: Arc<Mutex<io::PipeWriter>>,
    }
    impl Write for Lines {
        fn write(&mut self, b: &[u8]) -> io::Result<usize> {
            self.buf.extend_from_slice(b);
            while let Some(i) = self.buf.iter().position(|&x| x == b'\n') {
                let line: Vec<u8> = self.buf.drain(..=i).collect();
                let line = String::from_utf8_lossy(&line).into_owned();
                let out = self.out.clone();
                std::thread::spawn(move || {
                    let reply = deck_accounts::machine::answer(&line);
                    let mut w = out.lock().unwrap_or_else(PoisonError::into_inner);
                    let _ = writeln!(w, "{reply}");
                    let _ = w.flush();
                });
            }
            Ok(b.len())
        }
        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }
    Ok(Conn {
        writer: Box::new(Lines {
            buf: Vec::new(),
            out: Arc::new(Mutex::new(writer)),
        }),
        reader: Box::new(reader),
        stop: Box::new(|| {}),
    })
}

/// Opens what a channel is for; the tests put their own sockets here.
pub type Dial = fn(&str) -> io::Result<Conn>;

fn dial(path: &str) -> io::Result<Conn> {
    if path == deck_accounts::machine::CHANNEL {
        machine_conn()
    } else {
        connect(path)
    }
}

/// `deck-server bridge`: serve stdin/stdout until stdin closes.
pub(crate) fn run() -> io::Result<()> {
    let stdin = io::stdin();
    let local = std::env::var("SSH_CONNECTION").ok();
    let local = local.as_deref().and_then(came_to);
    serve_at(stdin.lock(), Box::new(io::stdout()), dial, local)
}

/// The third field of `SSH_CONNECTION`: the address here that `ssh` came to.
fn came_to(connection: &str) -> Option<IpAddr> {
    let at = connection.split_whitespace().nth(2)?;
    // (A link-local one names its interface after a `%`.)
    let at: IpAddr = at.split('%').next()?.parse().ok()?;
    Some(at.to_canonical())
}

/// The bridge over any pair of streams, until `input` ends. Deck runs this
/// same code in its own process for the servers on its machine (it includes
/// this file), and as `deck-server bridge` through ssh for another machine.
pub fn serve(input: impl BufRead, output: Box<dyn Write + Send>) -> io::Result<()> {
    serve_with(input, output, dial)
}

/// [`serve`] with sockets of another kind.
pub fn serve_with(
    input: impl BufRead,
    output: Box<dyn Write + Send>,
    dial: Dial,
) -> io::Result<()> {
    serve_at(input, output, dial, None)
}

/// [`serve_with`], which says that Deck came to the address `local`.
pub fn serve_at(
    mut input: impl BufRead,
    mut output: Box<dyn Write + Send>,
    dial: Dial,
    local: Option<IpAddr>,
) -> io::Result<()> {
    let bridge = Arc::new(Bridge::default());
    let mut hello = json!({ "bridge": 1, "flow": 1 });
    if let Some(local) = local {
        hello["local"] = json!(local);
    }
    bridge.out.control(&hello);
    let writer = bridge.clone();
    spawn("bridge-out", move || {
        while let Some(frame) = writer.out.next() {
            let line = frame.line();
            if output
                .write_all(line.as_bytes())
                .and_then(|()| output.flush())
                .is_err()
            {
                writer.out.close();
            }
        }
    })?;
    let read = read_frames(&bridge, &mut input, dial);
    bridge.out.close();
    let all: Vec<_> = bridge.channels().drain().map(|(_, chan)| chan).collect();
    for chan in all {
        chan.close();
    }
    read
}

fn spawn(name: &str, work: impl FnOnce() + Send + 'static) -> io::Result<()> {
    std::thread::Builder::new()
        .name(name.into())
        .spawn(work)
        .map(drop)
}

fn read_frames(bridge: &Arc<Bridge>, input: &mut impl BufRead, dial: Dial) -> io::Result<()> {
    let mut line = String::new();
    // Deck gives credit, so it wants it too.
    let mut flow = false;
    loop {
        line.clear();
        if input.read_line(&mut line)? == 0 {
            return Ok(());
        }
        match parse(&line) {
            Frame::Open(c, path, terms) => {
                flow |= terms.window.is_some();
                let chan = Arc::new(Chan {
                    c,
                    terms,
                    inbox: Mutex::default(),
                    work: Condvar::new(),
                });
                bridge.out.open(c, terms);
                bridge.channels().insert(c, chan.clone());
                let (at, own) = (bridge.clone(), chan.clone());
                let started = spawn("bridge-channel", move || at.run(&own, &path, dial));
                if let Err(err) = started {
                    bridge.fail(&chan, &err.to_string(), "other");
                }
            }
            Frame::Data(c, d) => {
                let chan = bridge.channels().get(&c).cloned();
                let size = d.len();
                if !chan.is_some_and(|chan| chan.put(d)) && flow {
                    bridge.out.control(&flow::credit(c, size));
                }
            }
            Frame::Credit(c, n) => bridge.out.credit(c, n),
            Frame::Close(c) => {
                let gone = bridge.channels().remove(&c);
                bridge.out.cancel(c, None);
                if let Some(chan) = gone {
                    chan.close();
                }
            }
            Frame::Bad => {}
        }
        // Rare, and as large as an attachment's piece.
        if line.capacity() > 1024 * 1024 {
            line = String::new();
        }
    }
}

/// One open channel: what Deck sent and its socket has not taken yet.
struct Chan {
    c: u64,
    terms: Terms,
    inbox: Mutex<Inbox>,
    work: Condvar,
}

#[derive(Default)]
struct Inbox {
    data: VecDeque<String>,
    stop: Option<Stop>,
    closed: bool,
}

impl Chan {
    fn inbox(&self) -> MutexGuard<'_, Inbox> {
        self.inbox.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Text for the socket; `false` when the channel is closed.
    fn put(&self, d: String) -> bool {
        let mut inbox = self.inbox();
        if !inbox.closed {
            inbox.data.push_back(d);
            self.work.notify_one();
        }
        !inbox.closed
    }

    /// The next text for the socket; waits for it. `None`: closed.
    fn take(&self) -> Option<String> {
        let mut inbox = self.inbox();
        while !inbox.closed {
            if let Some(d) = inbox.data.pop_front() {
                return Some(d);
            }
            inbox = self
                .work
                .wait(inbox)
                .unwrap_or_else(PoisonError::into_inner);
        }
        None
    }

    /// Release the socket at once, whatever its threads are doing.
    fn close(&self) {
        let mut inbox = self.inbox();
        inbox.closed = true;
        inbox.data.clear();
        if let Some(stop) = inbox.stop.take() {
            stop();
        }
        self.work.notify_all();
    }
}

/// What the threads of one bridge share.
#[derive(Default)]
struct Bridge {
    out: Outbox,
    /// The open channels. A channel leaves when Deck closes it or when its
    /// socket closes (the server answered and hung up): either way its socket
    /// handles are released at once, so a long-lived bridge does not run out of
    /// file descriptors.
    channels: Mutex<HashMap<u64, Arc<Chan>>>,
}

impl Bridge {
    fn channels(&self) -> MutexGuard<'_, HashMap<u64, Arc<Chan>>> {
        self.channels.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Take `chan` out; `false` when Deck closed it first.
    fn leave(&self, chan: &Arc<Chan>) -> bool {
        let mut channels = self.channels();
        let own = channels
            .get(&chan.c)
            .is_some_and(|there| Arc::ptr_eq(there, chan));
        if own {
            channels.remove(&chan.c);
        }
        drop(channels);
        chan.close();
        own
    }

    /// End `chan` with an error in place of what it still had to say.
    fn fail(&self, chan: &Arc<Chan>, why: &str, kind: &str) {
        if self.leave(chan) {
            let last = json!({ "c": chan.c, "err": why, "kind": kind });
            self.out.cancel(chan.c, Some(&last));
        }
    }

    /// The next text for the socket's request, credited as soon as it is here.
    fn receive(&self, chan: &Chan) -> Option<String> {
        let d = chan.take()?;
        self.credit(chan, d.len());
        Some(d)
    }

    fn credit(&self, chan: &Chan, n: usize) {
        if chan.terms.window.is_some() {
            self.out.control(&flow::credit(chan.c, n));
        }
    }

    /// A channel's own thread: gather the request, connect, write it, then
    /// write what else Deck sends.
    fn run(self: &Arc<Self>, chan: &Arc<Chan>, path: &str, dial: Dial) {
        let mut request = String::new();
        while !request.ends_with('\n') {
            let Some(d) = self.receive(chan) else {
                return;
            };
            request.push_str(&d);
            if request.len() > LONGEST {
                let why = format!("the request is longer than {} MB", LONGEST >> 20);
                return self.fail(chan, &why, "too_big");
            }
        }
        let asked = Instant::now();
        let conn = match dial(path) {
            Ok(conn) => conn,
            Err(err) => return self.fail(chan, &err.to_string(), kind_name(&err)),
        };
        {
            let mut inbox = chan.inbox();
            if inbox.closed {
                return (conn.stop)();
            }
            inbox.stop = Some(conn.stop);
        }
        let mut writer = conn.writer;
        let mut write = |d: &str| {
            writer
                .write_all(d.as_bytes())
                .and_then(|()| writer.flush())
                .is_ok()
        };
        let mut taken = write(&request);
        drop(request);
        // Read only now: a Windows pipe handle opened for synchronous I/O
        // serialises reads and writes, so a read waiting for the reply would
        // hold the request back. A socket that did not take the request may
        // have said why before it closed: that is still read, and then the end.
        let (at, own, reader) = (self.clone(), chan.clone(), conn.reader);
        if let Err(err) = spawn("bridge-pump", move || at.pump(&own, reader, asked)) {
            return self.fail(chan, &err.to_string(), "other");
        }
        while let Some(d) = chan.take() {
            taken = taken && write(&d);
            self.credit(chan, d.len());
        }
    }

    /// Forward what the socket says until it closes or Deck closed the
    /// channel. An ordinary reply is read to its end whatever the link does:
    /// the server gives a reader 5 s. A stream is read only as fast as it goes
    /// out. `asked`: when the whole request was here.
    fn pump(&self, chan: &Arc<Chan>, mut reader: Box<dyn Read + Send>, asked: Instant) {
        let mut buf = vec![0; 16 * 1024];
        // (A server may take its time to hang up after the last byte.)
        let mut last = asked;
        loop {
            let room = if chan.terms.stream {
                match self.out.space(chan.c) {
                    Some(room) => room.min(buf.len()),
                    None => return,
                }
            } else {
                buf.len()
            };
            let n = match reader.read(&mut buf[..room]) {
                Ok(0) => break,
                Ok(n) => {
                    last = Instant::now();
                    n
                }
                Err(err) if err.kind() == io::ErrorKind::Interrupted => continue,
                Err(_) => break,
            };
            match self.out.push(chan.c, &buf[..n]) {
                Some(waiting) if waiting > LONGEST => {
                    let why = format!("the reply is longer than {} MB", LONGEST >> 20);
                    return self.fail(chan, &why, "too_big");
                }
                Some(_) => {}
                None => return,
            }
        }
        if self.leave(chan) {
            let close = json!({ "c": chan.c, "close": true });
            if chan.terms.stream {
                self.out.finish(chan.c, &close);
            } else {
                let serve = last.saturating_duration_since(asked);
                self.out.finish_timed(chan.c, &close, serve);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::mpsc::{self, Receiver};
    use std::time::{Duration, Instant};

    const SOON: Duration = Duration::from_secs(10);

    #[test]
    fn frames_parse() {
        let old = Terms {
            prio: 1,
            window: None,
            stream: false,
        };
        assert_eq!(
            parse(r#"{"c":3,"open":"/h/herdr.sock"}"#),
            Frame::Open(3, "/h/herdr.sock".into(), old)
        );
        assert_eq!(
            parse(r#"{"c":3,"open":"/h/herdr.sock","prio":2,"window":32768,"stream":true}"#),
            Frame::Open(
                3,
                "/h/herdr.sock".into(),
                Terms {
                    prio: 2,
                    window: Some(32768),
                    stream: true
                }
            )
        );
        assert_eq!(
            parse("{\"c\":3,\"d\":\"{\\\"id\\\":1}\\n\"}\n"),
            Frame::Data(3, "{\"id\":1}\n".into())
        );
        assert_eq!(parse(r#"{"c":3,"credit":70}"#), Frame::Credit(3, 70));
        assert_eq!(parse(r#"{"c":3,"close":true}"#), Frame::Close(3));
        assert_eq!(parse("nope"), Frame::Bad);
        assert_eq!(parse(r#"{"open":"/x"}"#), Frame::Bad);
    }

    #[test]
    fn the_machine_channel_answers_like_a_socket() {
        let mut conn = machine_conn().unwrap();
        conn.writer
            .write_all(b"{\"id\":\"7\",\"method\":\"deck.transfer.status\",\"params\":{\"job\":\"none\"}}\n")
            .unwrap();
        let mut line = String::new();
        io::BufReader::new(conn.reader)
            .read_line(&mut line)
            .unwrap();
        let v: Value = serde_json::from_str(&line).unwrap();
        assert_eq!(v["id"], json!("7"));
        assert!(
            v["error"]["message"].as_str().unwrap().contains("no job"),
            "{line}"
        );
    }

    #[test]
    fn error_kinds_have_names() {
        let e = |k| io::Error::from(k);
        assert_eq!(kind_name(&e(io::ErrorKind::NotFound)), "not_found");
        assert_eq!(kind_name(&e(io::ErrorKind::ConnectionRefused)), "refused");
        assert_eq!(kind_name(&e(io::ErrorKind::PermissionDenied)), "denied");
        assert_eq!(kind_name(&e(io::ErrorKind::TimedOut)), "other");
    }

    /// What the endless socket was read for.
    static READ: AtomicUsize = AtomicUsize::new(0);

    struct Endless;
    impl Read for Endless {
        fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
            buf.fill(b'e');
            READ.fetch_add(buf.len(), Ordering::SeqCst);
            Ok(buf.len())
        }
    }

    /// Takes nothing until it is stopped.
    struct Stuck(Receiver<()>);
    impl Write for Stuck {
        fn write(&mut self, _: &[u8]) -> io::Result<usize> {
            let _ = self.0.recv();
            Err(io::ErrorKind::BrokenPipe.into())
        }
        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }
    impl Read for Stuck {
        fn read(&mut self, _: &mut [u8]) -> io::Result<usize> {
            let _ = self.0.recv();
            Ok(0)
        }
    }

    /// Says how long the request was when all of it came within `most` after
    /// connecting, as the API socket wants it; else hangs up without a word.
    struct Hasty {
        until: Instant,
        got: usize,
        reply: Option<mpsc::Sender<String>>,
    }
    impl Write for Hasty {
        fn write(&mut self, b: &[u8]) -> io::Result<usize> {
            if Instant::now() > self.until {
                self.reply = None;
                return Err(io::ErrorKind::BrokenPipe.into());
            }
            self.got += b.len();
            if b.ends_with(b"\n") {
                if let Some(reply) = self.reply.take() {
                    let _ = reply.send(format!("{}\n", self.got));
                }
            }
            Ok(b.len())
        }
        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }
    struct Said(Receiver<String>);
    impl Read for Said {
        fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
            let text = self.0.recv().unwrap_or_default();
            buf[..text.len()].copy_from_slice(text.as_bytes());
            Ok(text.len())
        }
    }

    /// `big:N` says N bytes and closes, `stuck` neither reads nor writes,
    /// `endless` never ends, `slow` takes a while to connect, `hasty:MS`
    /// waits so long for the request.
    fn fake(path: &str) -> io::Result<Conn> {
        let none: Stop = Box::new(|| {});
        let said = |text: String, stop| Conn {
            writer: Box::new(io::sink()),
            reader: Box::new(io::Cursor::new(text.into_bytes())),
            stop,
        };
        match path.split_once(':').unwrap_or((path, "")) {
            ("big", n) => Ok(said("x".repeat(n.parse().unwrap()) + "\n", none)),
            ("slow", ms) => {
                std::thread::sleep(Duration::from_millis(ms.parse().unwrap()));
                Ok(said("late\n".into(), none))
            }
            ("hasty", ms) => {
                let (tx, rx) = mpsc::channel();
                Ok(Conn {
                    writer: Box::new(Hasty {
                        until: Instant::now() + Duration::from_millis(ms.parse().unwrap()),
                        got: 0,
                        reply: Some(tx),
                    }),
                    reader: Box::new(Said(rx)),
                    stop: none,
                })
            }
            ("endless", _) => Ok(Conn {
                writer: Box::new(io::sink()),
                reader: Box::new(Endless),
                stop: none,
            }),
            ("stuck", _) => {
                let (w, writer) = mpsc::channel();
                let (r, reader) = mpsc::channel();
                Ok(Conn {
                    writer: Box::new(Stuck(writer)),
                    reader: Box::new(Stuck(reader)),
                    stop: Box::new(move || {
                        let _ = (w.send(()), r.send(()));
                    }),
                })
            }
            _ => Err(io::ErrorKind::NotFound.into()),
        }
    }

    /// A bridge between two pipes, as a Deck sees it.
    struct Rig {
        input: io::PipeWriter,
        frames: Receiver<Value>,
    }

    impl Rig {
        fn new() -> Rig {
            let (r, input) = io::pipe().unwrap();
            let (output, w) = io::pipe().unwrap();
            std::thread::spawn(move || serve_with(io::BufReader::new(r), Box::new(w), fake));
            let (tx, frames) = mpsc::channel();
            std::thread::spawn(move || {
                for line in io::BufReader::new(output).lines().map_while(Result::ok) {
                    let _ = tx.send(serde_json::from_str(&line).unwrap());
                }
            });
            let rig = Rig { input, frames };
            assert_eq!(rig.next(), json!({ "bridge": 1, "flow": 1 }));
            rig
        }

        fn say(&mut self, frame: Value) {
            writeln!(self.input, "{frame}").unwrap();
        }

        fn open(&mut self, c: u64, path: &str, prio: u8, stream: bool) {
            self.say(json!({ "c": c, "open": path, "prio": prio, "window": flow::LANE, "stream": stream }));
            self.say(json!({ "c": c, "d": "{}\n" }));
        }

        fn next(&self) -> Value {
            self.frames.recv_timeout(SOON).expect("a frame")
        }

        /// Frames until `end`, giving credit for the data: bytes by channel.
        fn until(&mut self, end: impl Fn(&Value) -> bool) -> HashMap<u64, usize> {
            let mut got = HashMap::new();
            loop {
                let v = self.next();
                let c = v["c"].as_u64().unwrap();
                if let Some(d) = v["d"].as_str() {
                    assert!(d.len() <= flow::FRAME);
                    *got.entry(c).or_default() += d.len();
                    self.say(flow::credit(c, d.len()));
                }
                if end(&v) {
                    return got;
                }
            }
        }
    }

    fn closed(c: u64) -> impl Fn(&Value) -> bool {
        move |v| v["c"] == c && v["close"] == true
    }

    #[test]
    fn a_reply_longer_than_the_lane_comes_whole_and_then_the_end() {
        let mut rig = Rig::new();
        rig.open(1, "big:3000000", 3, false);
        assert_eq!(rig.until(closed(1))[&1], 3_000_001);
        rig.open(2, "nothing", 1, false);
        rig.until(|v| v["kind"] == "not_found");
    }

    #[test]
    fn without_credit_a_lane_stops_and_only_p0_goes_on() {
        let mut rig = Rig::new();
        rig.open(1, "big:3000000", 3, false);
        let mut got = 0;
        while let Ok(v) = rig.frames.recv_timeout(Duration::from_millis(500)) {
            got += v["d"].as_str().map_or(0, str::len);
        }
        assert_eq!(got, flow::LANE - flow::KEPT);
        rig.open(2, "big:5", 0, false);
        let ping = loop {
            let v = rig.next();
            if v["d"].is_string() {
                break v;
            }
        };
        assert_eq!(ping, json!({ "c": 2, "d": "xxxxx\n" }));
    }

    #[test]
    fn a_call_ends_with_its_times_and_a_stream_does_not() {
        let mut rig = Rig::new();
        rig.open(1, "slow:80", 1, false);
        let end = loop {
            let v = rig.next();
            if closed(1)(&v) {
                break v;
            }
        };
        let told = flow::Told::of(&end).expect("times");
        assert!(told.serve_us >= 80_000, "{told:?}");
        rig.open(2, "big:5", 2, true);
        rig.until(|v| *v == json!({ "c": 2, "close": true }));
        // One that closes before it said anything still ends well.
        rig.open(3, "big:3000000", 3, false);
        rig.next();
        rig.say(json!({ "c": 3, "close": true }));
        rig.open(4, "big:5", 1, false);
        rig.until(closed(4));
    }

    #[test]
    fn the_hello_says_where_ssh_came_to() {
        for (connection, local) in [
            ("192.0.2.7 50022 198.51.100.4 22", Some("198.51.100.4")),
            ("2001:db8::7 50022 2001:db8::4 22", Some("2001:db8::4")),
            (
                "192.0.2.7 50022 ::ffff:198.51.100.4 22",
                Some("198.51.100.4"),
            ),
            ("fe80::7%eth0 50022 fe80::4%eth0 22", Some("fe80::4")),
            ("192.0.2.7 50022", None),
            ("a b c d", None),
        ] {
            let at = came_to(connection);
            assert_eq!(at.map(|at| at.to_string()).as_deref(), local);
        }
        let (input, _open) = io::pipe().unwrap();
        let (output, w) = io::pipe().unwrap();
        let local = "198.51.100.4".parse().ok();
        std::thread::spawn(move || serve_at(io::BufReader::new(input), Box::new(w), fake, local));
        let mut line = String::new();
        io::BufReader::new(output).read_line(&mut line).unwrap();
        let hello = json!({ "bridge": 1, "flow": 1, "local": "198.51.100.4" });
        assert_eq!(serde_json::from_str::<Value>(&line).unwrap(), hello);
    }

    #[test]
    fn a_deck_without_flow_gets_everything_and_no_credit() {
        let mut rig = Rig::new();
        rig.say(json!({ "c": 1, "open": "big:3000000" }));
        rig.say(json!({ "c": 1, "d": "{}\n" }));
        rig.say(json!({ "c": 9, "d": "{}\n" }));
        let mut got = 0;
        loop {
            let v = rig.next();
            assert!(v.get("credit").is_none());
            got += v["d"].as_str().map_or(0, str::len);
            if closed(1)(&v) {
                break;
            }
        }
        assert_eq!(got, 3_000_001);
    }

    #[test]
    fn a_reply_that_is_too_long_ends_with_an_error() {
        let mut rig = Rig::new();
        rig.open(1, "endless", 3, false);
        let last = loop {
            let v = rig.next();
            if v.get("err").is_some() {
                break v;
            }
        };
        assert_eq!(last["kind"], "too_big");
        assert_eq!(last["err"], "the reply is longer than 16 MB");
        // A stream of the same socket is read only as far as its window.
        let before = READ.load(Ordering::SeqCst);
        rig.open(2, "endless", 2, true);
        std::thread::sleep(Duration::from_millis(300));
        assert_eq!(READ.load(Ordering::SeqCst) - before, flow::LANE);
    }

    #[test]
    fn a_socket_that_takes_nothing_delays_nobody() {
        let mut rig = Rig::new();
        // (With its request, so that it connects and gets stuck.)
        rig.open(1, "stuck", 1, false);
        rig.open(2, "slow:3000", 1, false);
        for _ in 0..6 {
            rig.say(json!({ "c": 1, "d": "y".repeat(8000) }));
        }
        let began = Instant::now();
        rig.open(3, "big:100000", 1, false);
        assert_eq!(rig.until(closed(3))[&3], 100_001);
        assert!(began.elapsed() < Duration::from_secs(2));
        // Its bytes come back when Deck closes it: what is sent after that is
        // credited at once.
        rig.say(json!({ "c": 1, "close": true }));
        rig.say(json!({ "c": 1, "d": "after" }));
        rig.until(|v| *v == flow::credit(1, 5));
    }

    /// A long request takes many round trips; the socket sees none of them.
    #[test]
    fn the_socket_is_opened_when_the_whole_request_is_here() {
        let mut rig = Rig::new();
        let piece = "y".repeat(flow::FRAME);
        rig.say(json!({ "c": 1, "open": "hasty:300", "prio": 1, "window": flow::LANE }));
        for _ in 0..30 {
            rig.say(json!({ "c": 1, "d": piece }));
            // It is credited while it gathers, else a window would never pass.
            assert_eq!(rig.next(), flow::credit(1, piece.len()));
            std::thread::sleep(Duration::from_millis(20));
        }
        rig.say(json!({ "c": 1, "d": "\n" }));
        assert_eq!(rig.next(), flow::credit(1, 1));
        let said = format!("{}\n", 30 * piece.len() + 1);
        assert_eq!(rig.next(), json!({ "c": 1, "d": said }));
        // An old Deck sends it in one piece and gets no credit.
        rig.say(json!({ "c": 2, "open": "hasty:300" }));
        rig.say(json!({ "c": 2, "d": "x".repeat(1_400_000) + "\n" }));
        let v = loop {
            let v = rig.next();
            if v["c"] == 2 {
                break v;
            }
        };
        assert_eq!(v, json!({ "c": 2, "d": "1400001\n" }));
    }

    #[test]
    fn a_request_without_an_end_is_refused() {
        let mut rig = Rig::new();
        rig.say(json!({ "c": 1, "open": "big:1" }));
        for _ in 0..17 {
            rig.say(json!({ "c": 1, "d": "y".repeat(1024 * 1024) }));
        }
        let v = rig.next();
        assert_eq!(v["kind"], "too_big");
        assert_eq!(v["err"], "the request is longer than 16 MB");
    }

    #[test]
    fn channels_that_ended_are_forgotten() {
        let bridge = Arc::new(Bridge::default());
        let terms = Terms {
            prio: 1,
            window: None,
            stream: false,
        };
        for c in 0..50 {
            let chan = Arc::new(Chan {
                c,
                terms,
                inbox: Mutex::default(),
                work: Condvar::new(),
            });
            bridge.out.open(c, terms);
            bridge.channels().insert(c, chan.clone());
            chan.put("{}\n".into());
            bridge.run(&chan, "big:20", fake);
        }
        while let Some(frame) = bridge.out.next() {
            if frame.line().contains("\"c\":49,\"close\"") {
                break;
            }
        }
        // Its last word is heard before its place is given up.
        let end = std::time::Instant::now() + std::time::Duration::from_secs(10);
        while !(bridge.channels().is_empty() && bridge.out.load().channels == 0) {
            assert!(std::time::Instant::now() < end, "channels stay");
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
    }
}
