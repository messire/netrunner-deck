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
//! Blocking discipline (roadmap R3): every [`call`] runs its socket I/O on a
//! helper thread and the caller waits at most [`CALL_TIMEOUT`]; at most
//! [`MAX_CONCURRENT_CALLS`] request/reply connections are open at once so the
//! Windows named-pipe listener is not hit with `ERROR_PIPE_BUSY`. The
//! long-lived [`subscribe`] connection is outside both limits.

use std::collections::HashMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::path::PathBuf;
use std::sync::{mpsc, Condvar, Mutex, PoisonError};
use std::time::{Duration, Instant};

use serde_json::{json, Value};

use crate::endpoint::{Endpoint, Stream};

/// Upper bound for one request/reply exchange, including waiting for a
/// connection slot. Applies on every platform: `std::fs::File` has no read
/// timeout on Windows, so the deadline is enforced by the caller instead.
pub const CALL_TIMEOUT: Duration = Duration::from_secs(15);

/// ARCHIVES' scan reads the head and tail of every transcript on the
/// machine; the first one after Deck starts (cold caches, thousands of
/// transcripts on a busy node) can take well over [`CALL_TIMEOUT`].
pub const SCAN_TIMEOUT: Duration = Duration::from_secs(120);

/// CYBERWARE's PREVIEW waits for the model; the server gives it 40 seconds.
const PREVIEW_TIMEOUT: Duration = Duration::from_secs(45);

/// How long one request may take: [`SCAN_TIMEOUT`] for the archive scan,
/// [`PREVIEW_TIMEOUT`] for a persona's preview,
/// [`CALL_TIMEOUT`] for everything else.
pub fn deadline_for(method: &str) -> Duration {
    if method == "deck.archive.scan" {
        SCAN_TIMEOUT
    } else if method == "deck.persona.preview" {
        PREVIEW_TIMEOUT
    } else {
        CALL_TIMEOUT
    }
}

/// How many request/reply connections may be open at the same time.
/// Herdr's listener is an `interprocess` local socket; on Windows a client
/// that connects while no pipe instance is free gets `ERROR_PIPE_BUSY`.
const MAX_CONCURRENT_CALLS: usize = 2;

/// The same for a server reached over SSH.
const MAX_REMOTE_CALLS: usize = 8;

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

/// Least read timeout of request/reply connections (the call deadline covers it too).
const CALL_READ_TIMEOUT: Duration = Duration::from_secs(20);

/// Connect to the server. `None` leaves reads unbounded, which the
/// long-lived event stream needs: an idle subscription must not be torn
/// down just because nothing happened for a while.
fn connect_with(endpoint: &Endpoint, read_timeout: Option<Duration>) -> Result<Stream> {
    endpoint
        .connect(read_timeout)
        .map_err(|source| HerdrError::Connect {
            path: endpoint.address(),
            hint: if endpoint.is_remote() {
                ""
            } else {
                connect_hint(source.kind())
            },
            source,
        })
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

/// Releases its slot on drop, wherever the guard ends up (including on an
/// abandoned call thread).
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
    /// deadline passed while every slot was busy.
    fn acquire_until(&'static self, deadline: Instant) -> Option<SlotGuard> {
        let mut used = self.used.lock().unwrap_or_else(PoisonError::into_inner);
        while *used >= self.capacity {
            let now = Instant::now();
            if now >= deadline {
                return None;
            }
            let (guard, _) = self
                .freed
                .wait_timeout(used, deadline - now)
                .unwrap_or_else(PoisonError::into_inner);
            used = guard;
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

/// Slots for request/reply connections, one set per server socket (a busy or
/// hung server must not starve the others). `subscribe` does not use them.
/// Leaked on purpose: one small struct per server address ever used.
fn call_slots(endpoint: &Endpoint) -> &'static Semaphore {
    static SLOTS: Mutex<Option<HashMap<Endpoint, &'static Semaphore>>> = Mutex::new(None);
    let mut map = SLOTS.lock().unwrap_or_else(PoisonError::into_inner);
    map.get_or_insert_with(HashMap::new)
        .entry(endpoint.clone())
        .or_insert_with(|| {
            // A remote server has no pipe-instance limit; its round trips
            // are long, so more of them may be in flight.
            let cap = if endpoint.is_remote() {
                MAX_REMOTE_CALLS
            } else {
                MAX_CONCURRENT_CALLS
            };
            Box::leak(Box::new(Semaphore::new(cap)))
        })
}

/// Run `work` on a helper thread under a connection slot from `slots` and
/// wait for its result at most `timeout` (measured from entry, so slot
/// waiting and I/O share one deadline).
///
/// On timeout the helper thread is *not* killed — Rust has no safe way to
/// interrupt a blocking `read` on a pipe. It keeps its slot and exits on its
/// own when the pipe answers or closes (Herdr replies late, restarts or
/// exits); its late result is dropped because the receiver is gone. While
/// such a thread lingers, one of `MAX_CONCURRENT_CALLS` slots is unavailable;
/// if all slots are stuck, further calls fail with `Timeout` at the deadline
/// without connecting and without spawning more threads, so the number of
/// abandoned threads is bounded by the slot count. A mutating request that
/// times out may still be executed by the server later — only its reply is lost.
fn run_with_deadline<T, F>(
    slots: &'static Semaphore,
    method: &str,
    timeout: Duration,
    work: F,
) -> Result<T>
where
    T: Send + 'static,
    F: FnOnce() -> Result<T> + Send + 'static,
{
    let deadline = Instant::now() + timeout;
    let timed_out = || HerdrError::Timeout {
        method: method.to_owned(),
    };
    let slot = slots.acquire_until(deadline).ok_or_else(timed_out)?;
    let (tx, rx) = mpsc::channel();
    std::thread::Builder::new()
        .name(format!("herdr-call:{method}"))
        .spawn(move || {
            // Moved in so the slot is released exactly when this thread ends,
            // whether or not anyone is still waiting for the answer.
            let _slot = slot;
            // Receiver may be gone after a timeout; nothing to do then.
            let _ = tx.send(work());
        })?;
    match rx.recv_timeout(deadline.saturating_duration_since(Instant::now())) {
        Ok(result) => result,
        Err(mpsc::RecvTimeoutError::Timeout) => Err(timed_out()),
        Err(mpsc::RecvTimeoutError::Disconnected) => Err(HerdrError::Shape(format!(
            "call thread for {method} ended without a reply"
        ))),
    }
}

/// One request/reply exchange. Returns the `result` object.
///
/// Blocking: safe to call from a Tauri thread-pool command but never from the
/// main thread. Bounded by [`CALL_TIMEOUT`] and [`MAX_CONCURRENT_CALLS`].
pub fn call(endpoint: &Endpoint, method: &str, params: Value) -> Result<Value> {
    call_within(endpoint, method, params, deadline_for(method))
}

/// [`call`] with its own deadline (discovery pings use a short one).
pub fn call_within(
    endpoint: &Endpoint,
    method: &str,
    params: Value,
    timeout: Duration,
) -> Result<Value> {
    let owned_method = method.to_owned();
    let owned = endpoint.clone();
    // The socket's own read timeout must not cut a long call short.
    let read_timeout = timeout.max(CALL_READ_TIMEOUT);
    run_with_deadline(call_slots(endpoint), method, timeout, move || {
        call_blocking(&owned, &owned_method, params, read_timeout)
    })
}

/// The raw exchange: connect, write one request line, read one reply line.
fn call_blocking(
    endpoint: &Endpoint,
    method: &str,
    params: Value,
    read_timeout: Duration,
) -> Result<Value> {
    let mut stream = connect_with(endpoint, Some(read_timeout))?;
    let request = json!({ "id": next_id(), "method": method, "params": params });
    stream.write_all(serde_json::to_string(&request)?.as_bytes())?;
    stream.write_all(b"\n")?;
    stream.flush()?;
    let mut reader = BufReader::new(stream);
    let mut line = String::new();
    if reader
        .read_line(&mut line)
        .map_err(|e| opened(endpoint, e))?
        == 0
    {
        return Err(closed_without_reply(endpoint));
    }
    parse_reply(method, &line)
}

/// The bridge opens the server's socket after the request is on its way, so
/// "nothing there" / "refused" arrives as the first read's error: it is the
/// same connect failure a direct open would have given.
fn opened(endpoint: &Endpoint, err: std::io::Error) -> HerdrError {
    use std::io::ErrorKind::{ConnectionRefused, NotFound, PermissionDenied};
    match err.kind() {
        NotFound | ConnectionRefused | PermissionDenied => HerdrError::Connect {
            path: endpoint.address(),
            hint: if endpoint.is_remote() {
                ""
            } else {
                connect_hint(err.kind())
            },
            source: err,
        },
        _ => HerdrError::Io(err),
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
/// (`Io`, "event stream closed"), or a transport failure (`Io`/`Connect`).
///
/// Long-lived by design: it takes no slot from `CALL_SLOTS`, has no deadline
/// and no socket read timeout (an idle stream is normal); the caller already
/// runs it on a dedicated thread.
pub fn subscribe(
    endpoint: &Endpoint,
    types: &[&str],
    mut on_event: impl FnMut(Value) -> bool,
) -> Result<()> {
    const METHOD: &str = "events.subscribe";
    let mut stream = connect_with(endpoint, None)?;
    let subscriptions: Vec<Value> = types.iter().map(|t| json!({ "type": t })).collect();
    let request = json!({
        "id": next_id(),
        "method": METHOD,
        "params": { "subscriptions": subscriptions }
    });
    stream.write_all(serde_json::to_string(&request)?.as_bytes())?;
    stream.write_all(b"\n")?;
    stream.flush()?;
    let mut reader = BufReader::new(stream);
    let mut line = String::new();
    loop {
        line.clear();
        if reader
            .read_line(&mut line)
            .map_err(|e| opened(endpoint, e))?
            == 0
        {
            return Err(HerdrError::Io(std::io::Error::new(
                std::io::ErrorKind::UnexpectedEof,
                "event stream closed",
            )));
        }
        match classify_line(&line) {
            // Blank/garbage lines, and any repeated ack, are ignored. The
            // first meaningful line is expected to be the ack; an event
            // arriving before it is still forwarded (defensive against a
            // server that starts streaming immediately).
            LineClass::Skip | LineClass::Ack => continue,
            LineClass::Error(message) => {
                return Err(HerdrError::Api {
                    method: METHOD.to_owned(),
                    message,
                });
            }
            LineClass::Event(event) => {
                if !on_event(event) {
                    return Ok(());
                }
            }
        }
    }
}

/// A long-lived request whose reply is a stream of lines (`deck.agent.subscribe`):
/// every JSON object line goes to `on_line`, the head reply included, until it
/// returns `false` (`Ok`). An `error` reply, the stream closing or a transport
/// failure is an `Err`. Like [`subscribe`] it takes no call slot and has no
/// deadline; the caller runs it on its own thread.
pub fn stream(
    method: &str,
    endpoint: &Endpoint,
    params: Value,
    on_line: &mut dyn FnMut(Value) -> bool,
) -> Result<()> {
    let mut stream = connect_with(endpoint, None)?;
    let request = json!({ "id": next_id(), "method": method, "params": params });
    stream.write_all(serde_json::to_string(&request)?.as_bytes())?;
    stream.write_all(b"\n")?;
    stream.flush()?;
    let mut reader = BufReader::new(stream);
    let mut line = String::new();
    loop {
        line.clear();
        if reader
            .read_line(&mut line)
            .map_err(|e| opened(endpoint, e))?
            == 0
        {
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

/// Read the whole reply body when a method may answer with more than one line
/// (not used by the current methods; kept for `pane.stream` in the fork).
#[allow(dead_code)]
pub fn read_all(mut stream: impl Read) -> std::io::Result<String> {
    let mut out = String::new();
    stream.read_to_string(&mut out)?;
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::Arc;

    const SHORT: Duration = Duration::from_millis(150);
    const HANG: Duration = Duration::from_millis(1500);

    fn is_timeout(result: &Result<Value>, method: &str) -> bool {
        matches!(result, Err(HerdrError::Timeout { method: m }) if m == method)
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
    fn deadline_returns_work_result_when_it_finishes_in_time() {
        static SLOTS: Semaphore = Semaphore::new(2);
        let result = run_with_deadline(&SLOTS, "ping", HANG, || Ok(json!({ "ok": true })));
        assert_eq!(result.unwrap(), json!({ "ok": true }));
    }

    #[test]
    fn deadline_propagates_work_error() {
        static SLOTS: Semaphore = Semaphore::new(2);
        let result: Result<Value> = run_with_deadline(&SLOTS, "ping", HANG, || {
            Err(HerdrError::Shape("boom".into()))
        });
        assert!(matches!(result, Err(HerdrError::Shape(m)) if m == "boom"));
    }

    #[test]
    fn deadline_returns_timeout_when_work_hangs() {
        static SLOTS: Semaphore = Semaphore::new(2);
        let started = Instant::now();
        let result: Result<Value> = run_with_deadline(&SLOTS, "pane.read", SHORT, || {
            std::thread::sleep(HANG);
            Ok(Value::Null)
        });
        assert!(is_timeout(&result, "pane.read"), "got {result:?}");
        assert!(started.elapsed() < HANG, "caller waited for the hung work");
        assert_eq!(
            result.unwrap_err().to_string(),
            "timed out waiting for the server to answer pane.read"
        );
    }

    #[test]
    fn deadline_fails_without_running_work_when_all_slots_are_busy() {
        static SLOTS: Semaphore = Semaphore::new(1);
        let held = SLOTS
            .acquire_until(Instant::now())
            .expect("fresh semaphore has a slot");
        let ran = Arc::new(AtomicBool::new(false));
        let flag = Arc::clone(&ran);
        let result: Result<Value> = run_with_deadline(&SLOTS, "tab.list", SHORT, move || {
            flag.store(true, Ordering::SeqCst);
            Ok(Value::Null)
        });
        assert!(is_timeout(&result, "tab.list"), "got {result:?}");
        assert!(!ran.load(Ordering::SeqCst), "work ran without a slot");
        drop(held);
        let result = run_with_deadline(&SLOTS, "tab.list", HANG, || Ok(Value::Null));
        assert!(result.is_ok(), "slot was not released: {result:?}");
    }

    #[test]
    fn abandoned_thread_keeps_its_slot_until_it_exits() {
        static SLOTS: Semaphore = Semaphore::new(1);
        let result: Result<Value> = run_with_deadline(&SLOTS, "ping", SHORT, || {
            std::thread::sleep(HANG);
            Ok(Value::Null)
        });
        assert!(is_timeout(&result, "ping"), "got {result:?}");
        // Still hanging: the slot is taken.
        assert!(SLOTS.acquire_until(Instant::now() + SHORT).is_none());
        // Once the work finishes the thread exits and frees the slot.
        let slot = SLOTS.acquire_until(Instant::now() + HANG * 4);
        assert!(
            slot.is_some(),
            "slot never came back after the thread exited"
        );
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
        let a = SLOTS.acquire_until(Instant::now()).expect("slot 1");
        let b = SLOTS.acquire_until(Instant::now()).expect("slot 2");
        assert!(SLOTS.acquire_until(Instant::now() + SHORT).is_none());
        let waiter = std::thread::spawn(|| SLOTS.acquire_until(Instant::now() + HANG).is_some());
        std::thread::sleep(SHORT);
        drop(a);
        assert!(waiter.join().expect("waiter thread panicked"));
        drop(b);
    }
}
