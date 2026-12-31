//! Minimal client for Herdr's newline-delimited JSON API.
//!
//! Herdr listens on `<config dir>/herdr.sock`: a unix socket on unix, and on
//! Windows a named pipe whose name is that full path under `\\.\pipe\`.
//! Every request is one JSON line `{"id","method","params"}`; the reply is one
//! JSON line with either `result` or `error`. `events.subscribe` answers with
//! that same ack line, then keeps the connection open and streams one JSON
//! event per line (`{"event":"pane_updated", …}`, snake_case).
//!
//! Every connection, to a server here or on another machine, is a channel
//! of that machine's `deck-server bridge` (`endpoint.rs`); the protocol in it
//! is exactly the above.
//!
//! Blocking discipline (roadmap R3): a [`call`] waits at most its deadline
//! ([`CALL_TIMEOUT`] mostly), for a slot, for the machine's lane and for the
//! reply together. When that passes, or it is cancelled, its channel is closed
//! and its slot is free at once. Slots are counted for each server and
//! priority, so history never takes one that a person's call needs. The
//! long-lived [`subscribe`] and [`stream`] take none.
//!
//! A request that was sent may have been carried out though its reply was
//! lost. Nothing here sends one again.

use std::collections::HashMap;
use std::io::{BufRead, BufReader, Write};
use std::path::PathBuf;
use std::sync::{Arc, Condvar, Mutex, PoisonError};
use std::time::{Duration, Instant};

use deck_health::meter::Outcome;
use serde_json::{json, Value};

use crate::bridge::{Cancel, Link, Open};
use crate::endpoint::{Endpoint, Stream};
use crate::health::{self, Split, Timed};
use crate::lanes::{self, lane_of, Need, Prio};

/// Upper bound for one request/reply exchange, including waiting for a
/// connection slot.
pub const CALL_TIMEOUT: Duration = Duration::from_secs(15);

/// ARCHIVES' scan reads the head and tail of every transcript on the
/// machine; the first one after Deck starts (cold caches, thousands of
/// transcripts on a busy node) can take well over [`CALL_TIMEOUT`].
pub const SCAN_TIMEOUT: Duration = Duration::from_secs(120);

/// CYBERWARE's PREVIEW and learning from notes wait for a model; the server
/// gives a preview 40 seconds.
const PREVIEW_TIMEOUT: Duration = Duration::from_secs(45);

/// `git pull` and `git worktree remove` take what the repository needs, and
/// the server does not stop them when Deck stops waiting.
const GIT_TIMEOUT: Duration = Duration::from_secs(600);

/// A part of a file is up to 1.4 MB on its way, and a slow line has 50 KB/s.
const PART_TIMEOUT: Duration = Duration::from_secs(120);

/// How long one request may take.
pub fn deadline_for(method: &str) -> Duration {
    match method {
        "deck.archive.scan" => SCAN_TIMEOUT,
        "deck.persona.preview" | "deck.learn.from" => PREVIEW_TIMEOUT,
        "deck.uplink.pull" | "deck.archive.delete" => GIT_TIMEOUT,
        "deck.agent.attach" | "deck.transfer.export.read" | "deck.transfer.import.write" => {
            PART_TIMEOUT
        }
        _ => CALL_TIMEOUT,
    }
}

/// How many request/reply connections of each priority may be open to one
/// server at the same time. On this machine few: Herdr's listener is an
/// `interprocess` local socket, and on Windows a client that connects while no
/// pipe instance is free gets `ERROR_PIPE_BUSY`. P4 has its number for each of
/// its kinds: a scan or a delete takes minutes, git waits for its remotes, and
/// System Health is wanted just then.
const LOCAL_CALLS: [usize; 5] = [2, 2, 2, 1, 1];

/// The same for a server reached over SSH: its round trips are long.
const REMOTE_CALLS: [usize; 5] = [4, 8, 4, 2, 1];

#[derive(Debug, thiserror::Error)]
pub enum HerdrError {
    #[error("herdr server is not reachable at {path}: {source}{hint}")]
    Connect {
        path: String,
        source: std::io::Error,
        /// Human-readable cause for the common connect failures; empty otherwise.
        hint: &'static str,
    },
    #[error("io error talking to the server: {0}")]
    Io(#[from] std::io::Error),
    #[error("the server refused {method}: {message}")]
    Api { method: String, message: String },
    #[error("unexpected reply from the server: {0}")]
    Shape(String),
    #[error("timed out waiting for the server to answer {method}")]
    Timeout { method: String },
    #[error("{method} was cancelled")]
    Cancelled { method: String },
}

impl serde::Serialize for HerdrError {
    fn serialize<S: serde::Serializer>(&self, s: S) -> std::result::Result<S::Ok, S::Error> {
        s.serialize_str(&self.to_string())
    }
}

pub type Result<T> = std::result::Result<T, HerdrError>;

/// Where the default Herdr server's API endpoint lives (`HERDR_SOCKET_PATH`,
/// else `<config dir>/herdr.sock`).
pub fn socket_path() -> PathBuf {
    if let Ok(explicit) = std::env::var("HERDR_SOCKET_PATH") {
        return PathBuf::from(explicit);
    }
    config_dir().join("herdr.sock")
}

fn config_dir() -> PathBuf {
    if let Ok(dir) = std::env::var("HERDR_CONFIG_DIR") {
        return PathBuf::from(dir);
    }
    config_root().join("herdr")
}

/// The OS config root the server app dirs live in: `%APPDATA%` on Windows,
/// `$XDG_CONFIG_HOME` or `~/.config` elsewhere.
pub fn config_root() -> PathBuf {
    #[cfg(windows)]
    {
        if let Ok(appdata) = std::env::var("APPDATA") {
            return PathBuf::from(appdata);
        }
    }
    #[cfg(not(windows))]
    {
        if let Ok(xdg) = std::env::var("XDG_CONFIG_HOME") {
            return PathBuf::from(xdg);
        }
        if let Ok(home) = std::env::var("HOME") {
            return PathBuf::from(home).join(".config");
        }
    }
    PathBuf::from(".")
}

/// How long a long-lived stream may wait for its lane to come up.
const STREAM_CONNECT: Duration = Duration::from_secs(25);

/// Send `request` on the new connection `stream`.
fn ask(
    endpoint: &Endpoint,
    need: Need,
    params: Value,
    stream: std::io::Result<Stream>,
) -> Result<BufReader<Stream>> {
    let mut stream = stream.map_err(|source| failed(endpoint, need, source, true))?;
    let request = json!({ "id": next_id(), "method": need.method, "params": params });
    stream.write_all(format!("{request}\n").as_bytes())?;
    Ok(BufReader::new(stream))
}

/// The next line; empty at the end of the stream.
fn read_line(
    endpoint: &Endpoint,
    need: Need,
    reader: &mut BufReader<Stream>,
    line: &mut String,
) -> Result<()> {
    line.clear();
    match reader.read_line(line) {
        Ok(_) => Ok(()),
        Err(err) => Err(failed(endpoint, need, err, false)),
    }
}

/// Why a connect failed, in words the user can act on. `PermissionDenied`
/// on Windows means Herdr was started from an administrator terminal: the
/// pipe of an elevated process rejects unelevated clients (Herdr's own CLI
/// says the same). `NotFound` means no server is listening at the path.
fn connect_hint(kind: std::io::ErrorKind) -> &'static str {
    match kind {
        std::io::ErrorKind::PermissionDenied => {
            " — Herdr runs elevated (started from an administrator terminal). \
             Start Deck as administrator, or restart Herdr with \
             `herdr server --allow-unelevated-clients`"
        }
        std::io::ErrorKind::NotFound => " — is `herdr server` running?",
        _ => "",
    }
}

fn next_id() -> String {
    use std::sync::atomic::{AtomicU64, Ordering};
    static N: AtomicU64 = AtomicU64::new(1);
    format!("deck:{}", N.fetch_add(1, Ordering::Relaxed))
}

/// Counting semaphore over `std::sync` only (no extra crates). A slot is held
/// for the lifetime of a [`SlotGuard`].
struct Semaphore {
    capacity: usize,
    used: Mutex<usize>,
    freed: Condvar,
}

/// Releases its slot on drop.
struct SlotGuard {
    sem: &'static Semaphore,
}

impl Semaphore {
    const fn new(capacity: usize) -> Self {
        Self {
            capacity,
            used: Mutex::new(0),
            freed: Condvar::new(),
        }
    }

    /// Take a slot, waiting until `deadline` at most. `None` means the
    /// deadline passed while every slot was busy, or `cancel` came.
    fn acquire_until(
        &'static self,
        deadline: Instant,
        cancel: Option<&Cancel>,
    ) -> Option<SlotGuard> {
        let mut used = self.used.lock().unwrap_or_else(PoisonError::into_inner);
        while *used >= self.capacity {
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() || cancel.is_some_and(Cancel::is_cancelled) {
                return None;
            }
            (used, _) = self
                .freed
                .wait_timeout(used, left.min(Duration::from_millis(100)))
                .unwrap_or_else(PoisonError::into_inner);
        }
        *used += 1;
        Some(SlotGuard { sem: self })
    }
}

impl Drop for SlotGuard {
    fn drop(&mut self) {
        let mut used = self.sem.used.lock().unwrap_or_else(PoisonError::into_inner);
        *used = used.saturating_sub(1);
        self.sem.freed.notify_one();
    }
}

/// What of P4 does not wait for each other.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum Kind {
    Archive,
    Health,
    Other,
}

/// Slots for request/reply connections, one set per server socket (a busy or
/// hung server must not starve the others) and priority, in P4 one for each
/// [`Kind`].
/// Leaked on purpose: one small struct per server address ever used.
fn call_slots(endpoint: &Endpoint, method: &str, prio: Prio) -> &'static Semaphore {
    type Slots = HashMap<(Endpoint, Prio, Kind), &'static Semaphore>;
    static SLOTS: Mutex<Option<Slots>> = Mutex::new(None);
    let kind = match prio {
        Prio::P4 if method.starts_with("deck.archive.") => Kind::Archive,
        Prio::P4 if method.starts_with(lanes::HEALTH) => Kind::Health,
        _ => Kind::Other,
    };
    let mut map = SLOTS.lock().unwrap_or_else(PoisonError::into_inner);
    map.get_or_insert_with(HashMap::new)
        .entry((endpoint.clone(), prio, kind))
        .or_insert_with(|| {
            let calls = if endpoint.is_remote() {
                REMOTE_CALLS
            } else {
                LOCAL_CALLS
            };
            Box::leak(Box::new(Semaphore::new(calls[prio as usize])))
        })
}

/// One request/reply exchange. Returns the `result` object.
///
/// Blocking: safe to call from a Tauri thread-pool command but never from the
/// main thread.
pub fn call(endpoint: &Endpoint, method: &str, params: Value) -> Result<Value> {
    call_with(endpoint, method, params, How::default())
}

/// [`call`] with its own deadline (discovery pings use a short one).
pub fn call_within(
    endpoint: &Endpoint,
    method: &str,
    params: Value,
    timeout: Duration,
) -> Result<Value> {
    let how = How {
        timeout: Some(timeout),
        ..How::default()
    };
    call_with(endpoint, method, params, how)
}

/// What a caller may say about a call; `None` is what the method has.
#[derive(Clone, Copy, Default)]
pub struct How<'a> {
    /// Else [`lane_of`] the method. An older page of a transcript is P3, the
    /// first one P1.
    pub prio: Option<Prio>,
    /// Else [`deadline_for`] the method.
    pub timeout: Option<Duration>,
    /// Ends the call at once from another thread (`HerdrError::Cancelled`).
    pub cancel: Option<&'a Cancel>,
}

/// [`call`], as its caller wants it.
pub fn call_with(endpoint: &Endpoint, method: &str, params: Value, how: How) -> Result<Value> {
    let need = Need {
        method,
        prio: how.prio.unwrap_or_else(|| lane_of(method).1),
        deadline: Instant::now() + how.timeout.unwrap_or_else(|| deadline_for(method)),
        cancel: how.cancel,
    };
    // A command with an id is done once however often it comes, and it can be
    // asked about: so it need not wait for a connection that went deaf.
    if params["op"].is_object() || method == "deck.agent.op" {
        let call = || call_once(endpoint, need, params.clone());
        let machine = endpoint.machine();
        let (first, ended) = lanes::watched(&machine, &endpoint.socket(), need.deadline, call);
        return match ended {
            true => sent_again(first, call),
            false => first,
        };
    }
    call_once(endpoint, need, params)
}

/// What a server says of a command that may have been done before.
const NOBODY_KNOWS: [&str; 3] = [
    "it is being done already",
    "the server was started again since",
    "it was made too many commands ago",
];

/// The connection of the `first` try was ended; its answer may have come all the
/// same. Else the command may be done, and only a server that knows it can say
/// more: if the second try fails otherwise, `first` stands, so it is asked about.
fn sent_again(first: Result<Value>, again: impl FnOnce() -> Result<Value>) -> Result<Value> {
    if matches!(first, Ok(_) | Err(HerdrError::Api { .. })) {
        return first;
    }
    match again() {
        Ok(reply) => Ok(reply),
        Err(HerdrError::Api { method, message }) if !NOBODY_KNOWS.contains(&message.as_str()) => {
            Err(HerdrError::Api { method, message })
        }
        Err(_) => first,
    }
}

fn call_once(endpoint: &Endpoint, need: Need, params: Value) -> Result<Value> {
    let mut timed = health::begin(endpoint, need.method);
    let result = in_a_slot(endpoint, need, params, &mut timed);
    timed.end(outcome(&result));
    result
}

fn in_a_slot(endpoint: &Endpoint, need: Need, params: Value, timed: &mut Timed) -> Result<Value> {
    let slot = call_slots(endpoint, need.method, need.prio)
        .acquire_until(need.deadline, need.cancel)
        .ok_or_else(|| ran_out(need))?;
    timed.has_slot();
    let stream = endpoint.connect(need, false);
    // The channel and the slot are not held while a large reply is read.
    let line = exchange(endpoint, need, params, stream, timed)?;
    drop(slot);
    parse_reply(need.method, &line)
}

/// One request and its reply's line, over a new connection.
fn exchange(
    endpoint: &Endpoint,
    need: Need,
    params: Value,
    stream: std::io::Result<Stream>,
    timed: &mut Timed,
) -> Result<String> {
    if stream.is_ok() {
        timed.has_lane();
    }
    let mut reader = ask(endpoint, need, params, stream)?;
    let mut line = String::new();
    read_line(endpoint, need, &mut reader, &mut line)?;
    if line.is_empty() {
        return Err(closed_without_reply(endpoint));
    }
    let split = timed.replied();
    if endpoint.socket() == deck_accounts::machine::CHANNEL {
        // It ends only when Deck ends it, and tells no times.
        drop(reader);
        split.told(None);
    } else {
        reader.into_inner().leave(split);
    }
    Ok(line)
}

fn outcome<T>(result: &Result<T>) -> Outcome {
    match result {
        Ok(_) => Outcome::Answered,
        Err(HerdrError::Timeout { .. }) => Outcome::Timeout,
        Err(HerdrError::Cancelled { .. }) => Outcome::Cancelled,
        Err(_) => Outcome::Error,
    }
}

/// [`call`] over a link that is up already, in no slot: for the pulse, which
/// is one at a time and must not take the place of a person's call. With the
/// call's times, when there was a reply.
pub fn call_over(
    link: &Arc<Link>,
    endpoint: &Endpoint,
    method: &str,
    params: Value,
    timeout: Duration,
) -> (Result<Value>, Option<Arc<Split>>) {
    let need = Need {
        method,
        prio: lane_of(method).1,
        deadline: Instant::now() + timeout,
        cancel: None,
    };
    let how = Open {
        prio: need.prio as u8,
        deadline: Some(need.deadline),
        ..Open::default()
    };
    let mut timed = health::begin(endpoint, method);
    timed.has_slot();
    let stream = link.open(&endpoint.socket(), how);
    let line = exchange(endpoint, need, params, stream, &mut timed);
    let result = line.and_then(|line| parse_reply(method, &line));
    let split = timed.end(outcome(&result));
    (result, split)
}

fn ran_out(need: Need) -> HerdrError {
    let method = need.method.to_owned();
    if need.cancel.is_some_and(Cancel::is_cancelled) {
        HerdrError::Cancelled { method }
    } else {
        HerdrError::Timeout { method }
    }
}

/// What an io error of the connection means for the call. `connecting`: there
/// was no channel yet.
fn failed(endpoint: &Endpoint, need: Need, err: std::io::Error, connecting: bool) -> HerdrError {
    let late = Instant::now() >= need.deadline && err.kind() == std::io::ErrorKind::TimedOut;
    if late || need.cancel.is_some_and(Cancel::is_cancelled) {
        return ran_out(need);
    }
    opened(endpoint, err, connecting)
}

/// The bridge opens the server's socket after the request is on its way, so
/// "nothing there" / "refused" arrives as the first read's error: it is the
/// same connect failure a direct open would have given.
fn opened(endpoint: &Endpoint, err: std::io::Error, connecting: bool) -> HerdrError {
    use std::io::ErrorKind::{ConnectionRefused, NotFound, PermissionDenied};
    match err.kind() {
        NotFound | ConnectionRefused | PermissionDenied => {}
        _ if connecting => {}
        _ => return HerdrError::Io(err),
    }
    HerdrError::Connect {
        path: endpoint.address(),
        hint: if endpoint.is_remote() {
            ""
        } else {
            connect_hint(err.kind())
        },
        source: err,
    }
}

/// The stream ended before a reply line: the server went away mid-request
/// (or the bridge did), so it reads as "not reachable".
fn closed_without_reply(endpoint: &Endpoint) -> HerdrError {
    HerdrError::Connect {
        path: endpoint.address(),
        source: std::io::Error::new(
            std::io::ErrorKind::ConnectionAborted,
            "connection closed without a reply",
        ),
        hint: if endpoint.is_remote() {
            " — is the server running on that machine?"
        } else {
            ""
        },
    }
}

fn parse_reply(method: &str, line: &str) -> Result<Value> {
    let value: Value = serde_json::from_str(line.trim())
        .map_err(|err| HerdrError::Shape(format!("{err}: {}", line.trim())))?;
    if let Some(error) = value.get("error") {
        let message = error
            .get("message")
            .and_then(Value::as_str)
            .unwrap_or("unknown error");
        // What went wrong with a bot's question is told by the code: the panel goes by it.
        let code = error.get("code").and_then(Value::as_str);
        let message = match code {
            Some(code) if method.starts_with("deck.construct.") => format!("{code}: {message}"),
            _ => message.to_string(),
        };
        return Err(HerdrError::Api {
            method: method.into(),
            message,
        });
    }
    value
        .get("result")
        .cloned()
        .ok_or_else(|| HerdrError::Shape(format!("no result in reply to {method}")))
}

impl From<String> for HerdrError {
    fn from(message: String) -> Self {
        HerdrError::Shape(message)
    }
}

impl From<serde_json::Error> for HerdrError {
    fn from(err: serde_json::Error) -> Self {
        HerdrError::Shape(err.to_string())
    }
}

/// What one line of the `events.subscribe` stream means.
///
/// Wire format (docs/architecture.md F1): the subscription is acknowledged
/// with a normal reply `{"id","result":{…}}`; a refusal is
/// `{"id","error":{"message"}}`; every event afterwards is an object with an
/// `event` field in snake_case (`{"event":"pane_updated", …}`).
#[derive(Debug, PartialEq)]
enum LineClass {
    /// Subscription acknowledged (`result` present, no `event`).
    Ack,
    /// An event object, returned whole for the consumer.
    Event(Value),
    /// Server refused or aborted the subscription; carries the message.
    Error(String),
    /// Blank line, non-JSON, or JSON of a shape we do not know: ignore.
    Skip,
}

/// Pure classifier for one line of the event stream. Never fails: anything
/// unrecognisable is [`LineClass::Skip`] so a stray line cannot kill the
/// subscription, while a real `error` reply is surfaced as such.
fn classify_line(line: &str) -> LineClass {
    let trimmed = line.trim();
    if trimmed.is_empty() {
        return LineClass::Skip;
    }
    let Ok(value) = serde_json::from_str::<Value>(trimmed) else {
        return LineClass::Skip;
    };
    if !value.is_object() {
        return LineClass::Skip;
    }
    if value.get("event").is_some() {
        return LineClass::Event(value);
    }
    if let Some(error) = value.get("error") {
        let message = error
            .get("message")
            .and_then(Value::as_str)
            .unwrap_or("unknown error")
            .to_string();
        return LineClass::Error(message);
    }
    if value.get("result").is_some() {
        return LineClass::Ack;
    }
    LineClass::Skip
}

/// Open an event subscription and hand every event to `on_event`.
///
/// Returns `Ok(())` only when `on_event` returns `false` (the consumer is
/// gone). Every other way out is an error so the caller can report the link
/// as down: the server refusing the subscription (`Api`), closing the stream
/// (`Io`, "event stream closed"), a transport failure (`Io`/`Connect`), or
/// `cancel`, which ends it at once however quiet the server is (`Cancelled`).
///
/// Long-lived by design: it takes no call slot and its reads have no deadline
/// (an idle stream is normal); the caller already runs it on a dedicated thread.
pub fn subscribe(
    endpoint: &Endpoint,
    types: &[&str],
    cancel: &Cancel,
    mut on_event: impl FnMut(Value) -> bool,
) -> Result<()> {
    let subscriptions: Vec<Value> = types.iter().map(|t| json!({ "type": t })).collect();
    let params = json!({ "subscriptions": subscriptions });
    // The ack, and any line without an event, is not for the consumer.
    stream("events.subscribe", endpoint, params, cancel, &mut |line| {
        line.get("event").is_none() || on_event(line)
    })
}

/// A long-lived request whose reply is a stream of lines (`deck.agent.subscribe`):
/// every JSON object line goes to `on_line`, the head reply included, until it
/// returns `false` (`Ok`). An `error` reply, the stream closing, a transport
/// failure or `cancel`, which ends it at once whether or not a line comes, is
/// an `Err`. It takes no call slot and has no deadline; the caller runs it on
/// its own thread.
pub fn stream(
    method: &str,
    endpoint: &Endpoint,
    params: Value,
    cancel: &Cancel,
    on_line: &mut dyn FnMut(Value) -> bool,
) -> Result<()> {
    let need = Need {
        method,
        prio: lane_of(method).1,
        deadline: Instant::now() + STREAM_CONNECT,
        cancel: Some(cancel),
    };
    // Its reads have no deadline: an idle stream must not be torn down just
    // because nothing happened for a while.
    let mut reader = ask(endpoint, need, params, endpoint.connect(need, true))?;
    let mut line = String::new();
    loop {
        read_line(endpoint, need, &mut reader, &mut line)?;
        if line.is_empty() {
            return Err(HerdrError::Io(std::io::Error::new(
                std::io::ErrorKind::UnexpectedEof,
                "stream closed",
            )));
        }
        let Ok(value) = serde_json::from_str::<Value>(line.trim()) else {
            continue;
        };
        if !value.is_object() {
            continue;
        }
        if let LineClass::Error(message) = classify_line(&line) {
            return Err(HerdrError::Api {
                method: method.to_owned(),
                message,
            });
        }
        if !on_line(value) {
            return Ok(());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bridge::fake;

    const SHORT: Duration = Duration::from_millis(150);
    const HANG: Duration = Duration::from_millis(1500);

    #[test]
    fn what_waits_for_a_model_has_its_time() {
        for m in ["deck.persona.preview", "deck.learn.from"] {
            assert_eq!(deadline_for(m), PREVIEW_TIMEOUT, "{m}");
        }
        assert_eq!(deadline_for("deck.learn.list"), CALL_TIMEOUT);
    }

    /// At 50 KB/s, and with a pause of the line in it.
    #[test]
    fn a_part_of_a_file_has_time_on_a_slow_line() {
        let base64 = |bytes: u64| bytes * 4 / 3;
        for (method, part) in [
            ("deck.agent.attach", 1024 * 1024),
            ("deck.transfer.export.read", crate::machine::CHUNK),
            ("deck.transfer.import.write", crate::machine::CHUNK),
        ] {
            let needs = Duration::from_secs(base64(part) / 50_000);
            assert!(deadline_for(method) > needs * 3, "{method}");
        }
    }

    #[test]
    fn git_that_works_long_is_waited_for_and_keeps_no_chat_from_opening() {
        let here = Endpoint::Local("/long-git".into());
        for method in ["deck.uplink.pull", "deck.archive.delete"] {
            assert_eq!(deadline_for(method), Duration::from_secs(600), "{method}");
            let prio = lane_of(method).1;
            let slots = call_slots(&here, method, prio);
            let held: Vec<_> =
                std::iter::from_fn(|| slots.acquire_until(Instant::now(), None)).collect();
            assert!(!held.is_empty());
            for person in ["deck.transcript.page", "deck.agent.send", "deck.agent.node"] {
                let slots = call_slots(&here, person, lane_of(person).1);
                let free = slots.acquire_until(Instant::now(), None);
                assert!(free.is_some(), "{person} beside {method}");
            }
        }
        assert_eq!(deadline_for("deck.uplink.fetch"), CALL_TIMEOUT);
    }

    #[test]
    fn a_command_whose_connection_was_ended_is_sent_again() {
        let lost = || Err(HerdrError::Io(std::io::ErrorKind::TimedOut.into()));
        let api = |message: &str| {
            Err(HerdrError::Api {
                method: "m".into(),
                message: message.into(),
            })
        };
        let never = || -> Result<Value> { panic!("sent again") };
        // It was answered in the last moment.
        assert!(sent_again(Ok(json!(1)), never).is_ok());
        assert!(matches!(
            sent_again(api("no"), never),
            Err(HerdrError::Api { .. })
        ));
        assert_eq!(sent_again(lost(), || Ok(json!(2))).unwrap(), json!(2));
        // Its outcome is not known yet, which is not a refusal.
        for message in NOBODY_KNOWS {
            let unknown = sent_again(lost(), || api(message));
            assert!(matches!(unknown, Err(HerdrError::Io(_))), "{message}");
        }
        // Nor when the second one did not even get there.
        let no_way = sent_again(lost(), || {
            Err(HerdrError::Connect {
                path: "m".into(),
                source: std::io::ErrorKind::ConnectionRefused.into(),
                hint: "",
            })
        });
        assert!(matches!(no_way, Err(HerdrError::Io(_))));
        let refused = sent_again(lost(), || api("not open"));
        assert!(matches!(refused, Err(HerdrError::Api { .. })));
    }

    /// A server on a machine of its own, behind made-up bridges.
    fn server(name: &str) -> Endpoint {
        let at = Endpoint::parse(&format!("dev@{name}.example.com:/{name}")).unwrap();
        lanes::pretend(&at.machine(), |_, traffic| Ok(fake::link(traffic)));
        at
    }

    fn within<'a>(timeout: Duration) -> How<'a> {
        How {
            timeout: Some(timeout),
            ..How::default()
        }
    }

    #[test]
    fn connect_hint_explains_elevated_server_and_missing_server() {
        use std::io::ErrorKind;
        assert!(connect_hint(ErrorKind::PermissionDenied).contains("elevated"));
        assert!(connect_hint(ErrorKind::PermissionDenied).contains("--allow-unelevated-clients"));
        assert!(connect_hint(ErrorKind::NotFound).contains("running"));
        assert_eq!(connect_hint(ErrorKind::TimedOut), "");
    }

    #[test]
    fn connect_error_display_appends_the_hint() {
        let source = std::io::Error::from(std::io::ErrorKind::PermissionDenied);
        let err = HerdrError::Connect {
            path: "pipe-x".into(),
            hint: connect_hint(source.kind()),
            source,
        };
        let text = err.to_string();
        assert!(text.starts_with("herdr server is not reachable at pipe-x: "));
        assert!(text.ends_with("`herdr server --allow-unelevated-clients`"));
    }

    #[test]
    fn a_call_gets_its_reply_and_a_missing_server_is_named() {
        let at = server("reply");
        let v = call(&at, "deck.agent.send", json!({ "bytes": 100 })).unwrap();
        assert_eq!(v["text"].as_str().unwrap().len(), 100);
        let gone = Endpoint::parse("dev@reply.example.com:/nothing").unwrap();
        let err = call(&gone, "ping", json!({})).unwrap_err();
        assert!(
            matches!(&err, HerdrError::Connect { source, .. }
                if source.kind() == std::io::ErrorKind::NotFound),
            "{err:?}"
        );
        lanes::close(&at.machine());
    }

    #[test]
    fn a_call_that_ran_out_frees_its_slot_and_is_not_repeated() {
        let at = server("late");
        for _ in 0..30 {
            let began = Instant::now();
            let hang = json!({ "hang": true });
            let err = call_with(&at, "deck.agent.send", hang, within(SHORT / 3)).unwrap_err();
            assert_eq!(
                err.to_string(),
                "timed out waiting for the server to answer deck.agent.send"
            );
            assert!(began.elapsed() < HANG);
        }
        // More than there are slots, and every one is free again.
        assert_eq!(
            *call_slots(&at, "deck.agent.send", Prio::P1)
                .used
                .lock()
                .unwrap(),
            0
        );
        assert!(call(&at, "deck.agent.send", json!({})).is_ok());
        // Some may have been closed before they got there, none came twice.
        assert!(fake::requests("/late") <= 31);
        lanes::close(&at.machine());
    }

    #[test]
    fn history_takes_no_slot_a_person_needs() {
        let at = server("slots");
        let cancel = Cancel::default();
        let reads: Vec<_> = (0..10)
            .map(|_| {
                let (at, cancel) = (at.clone(), cancel.clone());
                std::thread::spawn(move || {
                    let how = How {
                        prio: Some(Prio::P3),
                        cancel: Some(&cancel),
                        ..How::default()
                    };
                    call_with(&at, "deck.transcript.page", json!({ "hang": true }), how)
                })
            })
            .collect();
        let began = Instant::now();
        while fake::requests("/slots") < REMOTE_CALLS[3] && began.elapsed() < HANG * 3 {
            std::thread::sleep(SHORT / 10);
        }
        std::thread::sleep(SHORT);
        assert_eq!(fake::requests("/slots"), REMOTE_CALLS[3]);
        for method in ["ping", "deck.agent.send", "pane.list"] {
            assert!(call_with(&at, method, json!({}), within(HANG)).is_ok());
        }
        // The chat changed: those that run and those that wait end together.
        let began = Instant::now();
        cancel.cancel();
        for r in reads {
            let ended = r.join().unwrap();
            assert!(
                matches!(ended, Err(HerdrError::Cancelled { .. })),
                "{ended:?}"
            );
        }
        assert!(began.elapsed() < HANG);
        assert_eq!(fake::requests("/slots"), REMOTE_CALLS[3] + 3);
        lanes::close(&at.machine());
    }

    #[test]
    fn archives_git_and_a_copy_do_not_wait_for_each_other() {
        let at = server("kinds");
        let chunk = "deck.transfer.export.read";
        let health = "deck.health.read";
        let kinds = ["deck.archive.scan", "deck.uplink.fetch", health, chunk];
        for busy in kinds {
            let prio = lane_of(busy).1;
            let slots = call_slots(&at, busy, prio);
            let held: Vec<_> =
                std::iter::from_fn(|| slots.acquire_until(Instant::now(), None)).collect();
            assert_eq!(held.len(), REMOTE_CALLS[prio as usize]);
            for other in kinds.into_iter().filter(|k| *k != busy) {
                let reply = call_with(&at, other, json!({}), within(HANG));
                assert!(reply.is_ok(), "{other} beside {busy}");
            }
            let same = call_with(&at, busy, json!({}), within(SHORT));
            assert!(matches!(same, Err(HerdrError::Timeout { .. })));
        }
        lanes::close(&at.machine());
    }

    #[test]
    fn a_stream_ends_on_its_consumer_and_on_cancel() {
        let at = server("stream");
        let mut seen = 0;
        let lines = json!({ "lines": true });
        let cancel = Cancel::default();
        let ended = stream("deck.agent.node", &at, lines, &cancel, &mut |_| {
            seen += 1;
            seen < 3
        });
        assert!(ended.is_ok() && seen == 3);
        let stop = cancel.clone();
        std::thread::spawn(move || {
            std::thread::sleep(SHORT);
            stop.cancel();
        });
        let hang = json!({ "hang": true });
        let ended = stream("deck.agent.chat", &at, hang, &cancel, &mut |_| true);
        assert!(matches!(ended, Err(HerdrError::Cancelled { .. })));
        lanes::close(&at.machine());
    }

    #[test]
    fn a_subscription_to_a_quiet_server_ends_on_cancel() {
        let at = Endpoint::parse("dev@quiet.example.com:/quiet").unwrap();
        lanes::pretend(&at.machine(), |_, traffic| Ok(fake::link(traffic)));
        let cancel = Cancel::default();
        let events = {
            let (at, cancel) = (at.clone(), cancel.clone());
            std::thread::spawn(move || subscribe(&at, &["pane.focused"], &cancel, |_| true))
        };
        let within = |what: &dyn Fn() -> bool| {
            let began = Instant::now();
            while !what() && began.elapsed() < HANG {
                std::thread::sleep(SHORT / 10);
            }
            what()
        };
        assert!(within(&|| fake::requests("/quiet") == 1));
        assert!(!events.is_finished());
        cancel.cancel();
        assert!(within(&|| events.is_finished()));
        let ended = events.join().unwrap();
        assert!(matches!(ended, Err(HerdrError::Cancelled { .. })));
        // The server is rid of it too.
        assert!(within(&|| fake::halves("/quiet") == 0));
        lanes::close(&at.machine());
    }

    // --- parse_reply -------------------------------------------------------

    #[test]
    fn parse_reply_returns_result_object() {
        let reply = parse_reply(
            "ping",
            r#"{"id":"deck:1","result":{"type":"pong","protocol":22}}"#,
        );
        assert_eq!(reply.unwrap(), json!({ "type": "pong", "protocol": 22 }));
    }

    #[test]
    fn parse_reply_tolerates_surrounding_whitespace_and_newline() {
        let reply = parse_reply("ping", "  {\"id\":\"x\",\"result\":{\"ok\":true}}\r\n");
        assert_eq!(reply.unwrap(), json!({ "ok": true }));
    }

    #[test]
    fn parse_reply_maps_error_with_message_to_api_error() {
        let reply = parse_reply(
            "pane.read",
            r#"{"id":"deck:2","error":{"code":"not_found","message":"pane not found"}}"#,
        );
        match reply {
            Err(HerdrError::Api { method, message }) => {
                assert_eq!(method, "pane.read");
                assert_eq!(message, "pane not found");
            }
            other => panic!("expected Api error, got {other:?}"),
        }
    }

    #[test]
    fn parse_reply_keeps_the_code_of_a_bots_error() {
        let reply = parse_reply(
            "deck.construct.hold.answer",
            r#"{"id":"deck:2","error":{"code":"already_answered","message":"H-1 is answered already: declined"}}"#,
        );
        assert_eq!(
            reply.unwrap_err().to_string(),
            "the server refused deck.construct.hold.answer: already_answered: H-1 is answered already: declined"
        );
    }

    #[test]
    fn parse_reply_error_without_message_uses_placeholder() {
        let reply = parse_reply("ping", r#"{"id":"deck:3","error":{"code":"weird"}}"#);
        match reply {
            Err(HerdrError::Api { method, message }) => {
                assert_eq!(method, "ping");
                assert_eq!(message, "unknown error");
            }
            other => panic!("expected Api error, got {other:?}"),
        }
    }

    #[test]
    fn parse_reply_error_wins_over_result_when_both_present() {
        let reply = parse_reply("ping", r#"{"id":"x","result":{},"error":{"message":"no"}}"#);
        assert!(matches!(reply, Err(HerdrError::Api { message, .. }) if message == "no"));
    }

    #[test]
    fn parse_reply_without_result_is_shape_error() {
        let reply = parse_reply("tab.list", r#"{"id":"deck:4"}"#);
        match reply {
            Err(HerdrError::Shape(text)) => assert_eq!(text, "no result in reply to tab.list"),
            other => panic!("expected Shape error, got {other:?}"),
        }
    }

    #[test]
    fn parse_reply_garbage_is_shape_error_mentioning_the_line() {
        let reply = parse_reply("ping", "this is not json\n");
        match reply {
            Err(HerdrError::Shape(text)) => {
                assert!(text.ends_with("this is not json"), "got {text}");
            }
            other => panic!("expected Shape error, got {other:?}"),
        }
    }

    #[test]
    fn parse_reply_empty_line_is_shape_error() {
        assert!(matches!(parse_reply("ping", ""), Err(HerdrError::Shape(_))));
        assert!(matches!(
            parse_reply("ping", "\n"),
            Err(HerdrError::Shape(_))
        ));
    }

    // --- classify_line -----------------------------------------------------

    #[test]
    fn classify_line_subscribe_ack_is_ack() {
        let line = r#"{"id":"deck:5","result":{"type":"events_subscribed"}}"#;
        assert_eq!(classify_line(line), LineClass::Ack);
        assert_eq!(
            classify_line("{\"id\":\"deck:5\",\"result\":null}\n"),
            LineClass::Ack
        );
    }

    #[test]
    fn classify_line_error_reply_carries_message() {
        let line = r#"{"id":"deck:6","error":{"code":"bad_request","message":"fake: refused"}}"#;
        assert_eq!(
            classify_line(line),
            LineClass::Error("fake: refused".into())
        );
    }

    #[test]
    fn classify_line_error_without_message_uses_placeholder() {
        let line = r#"{"id":"deck:7","error":{"code":"bad_request"}}"#;
        assert_eq!(
            classify_line(line),
            LineClass::Error("unknown error".into())
        );
    }

    #[test]
    fn classify_line_event_is_returned_whole() {
        let line = r#"{"event":"pane_updated","pane":{"pane_id":"w1:p1","agent":"claude"}}"#;
        let expected = json!({
            "event": "pane_updated",
            "pane": { "pane_id": "w1:p1", "agent": "claude" }
        });
        assert_eq!(classify_line(line), LineClass::Event(expected));
    }

    #[test]
    fn classify_line_event_key_wins_over_result_or_error() {
        // Defensive: a line that has `event` is an event even if a server
        // version also attaches `result`/`error` fields.
        let line = r#"{"event":"tab_closed","result":{}}"#;
        assert!(matches!(classify_line(line), LineClass::Event(_)));
    }

    #[test]
    fn classify_line_blank_is_skip() {
        assert_eq!(classify_line(""), LineClass::Skip);
        assert_eq!(classify_line("\n"), LineClass::Skip);
        assert_eq!(classify_line("   \r\n"), LineClass::Skip);
    }

    #[test]
    fn classify_line_garbage_is_skip() {
        assert_eq!(classify_line("not json at all"), LineClass::Skip);
        assert_eq!(classify_line("{\"id\":\"deck:8\""), LineClass::Skip);
        // Valid JSON but not a reply/event shape we know.
        assert_eq!(classify_line("42"), LineClass::Skip);
        assert_eq!(classify_line("{\"id\":\"deck:9\"}"), LineClass::Skip);
    }

    #[test]
    fn semaphore_blocks_at_capacity_and_wakes_on_release() {
        static SLOTS: Semaphore = Semaphore::new(2);
        let a = SLOTS.acquire_until(Instant::now(), None).expect("slot 1");
        let b = SLOTS.acquire_until(Instant::now(), None).expect("slot 2");
        assert!(SLOTS.acquire_until(Instant::now() + SHORT, None).is_none());
        let waiter =
            std::thread::spawn(|| SLOTS.acquire_until(Instant::now() + HANG, None).is_some());
        std::thread::sleep(SHORT);
        drop(a);
        assert!(waiter.join().expect("waiter thread panicked"));
        drop(b);
    }
}
