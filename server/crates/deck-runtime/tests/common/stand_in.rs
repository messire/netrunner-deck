//! A local stand-in for the Claude API: a loopback HTTP server that records
//! each request and answers with a scripted, possibly chunked or stalled
//! response. No outside network, no account, nothing billed.

use std::io::{Read, Write};
use std::net::{Shutdown, TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::Receiver;
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use deck_runtime::{AnthropicConfig, AnthropicProvider, ApiKey};
use serde_json::{json, Value};

/// The synthetic key the tests use; it must never show anywhere else.
pub const TEST_KEY: &str = "sk-test-SYNTHETIC-KEY-0123456789";

/// One piece of a scripted response.
pub enum Part {
    Bytes(Vec<u8>),
    Sleep(Duration),
    /// Waits until the receiver gets a message (or its sender is dropped).
    Wait(Receiver<()>),
    /// Stops sending and keeps the connection open until the client closes
    /// it (or 30 s pass).
    Hang,
}

pub type Reply = Vec<Part>;

/// A request as the server received it.
#[derive(Debug, Clone)]
pub struct Captured {
    pub head: String,
    pub body: Value,
}

impl Captured {
    pub fn header(&self, name: &str) -> Option<String> {
        self.head.lines().skip(1).find_map(|l| {
            let (k, v) = l.split_once(':')?;
            k.trim()
                .eq_ignore_ascii_case(name)
                .then(|| v.trim().to_string())
        })
    }
}

pub struct StandIn {
    pub port: u16,
    pub requests: Arc<Mutex<Vec<Captured>>>,
    /// Connections accepted, including ones that sent no full request.
    pub connections: Arc<AtomicUsize>,
    /// Set when a hanging connection saw the client go away.
    pub client_closed: Arc<AtomicBool>,
    stop: Arc<AtomicBool>,
    handle: Option<JoinHandle<()>>,
}

impl StandIn {
    pub fn start(replies: Vec<Reply>) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let port = listener.local_addr().unwrap().port();
        let requests = Arc::new(Mutex::new(Vec::new()));
        let connections = Arc::new(AtomicUsize::new(0));
        let client_closed = Arc::new(AtomicBool::new(false));
        let stop = Arc::new(AtomicBool::new(false));
        let (r, c, cc, s) = (
            requests.clone(),
            connections.clone(),
            client_closed.clone(),
            stop.clone(),
        );
        let handle = std::thread::spawn(move || {
            let mut replies = replies.into_iter();
            while !s.load(Ordering::SeqCst) {
                match listener.accept() {
                    Ok((stream, _)) => {
                        c.fetch_add(1, Ordering::SeqCst);
                        stream.set_nonblocking(false).unwrap();
                        let reply = replies.next().unwrap_or_else(|| {
                            vec![Part::Bytes(
                                b"HTTP/1.1 500 Internal Server Error\r\ncontent-length: 0\r\nconnection: close\r\n\r\n"
                                    .to_vec(),
                            )]
                        });
                        serve(stream, reply, &r, &cc);
                    }
                    Err(_) => std::thread::sleep(Duration::from_millis(5)),
                }
            }
        });
        Self {
            port,
            requests,
            connections,
            client_closed,
            stop,
            handle: Some(handle),
        }
    }

    pub fn url(&self) -> String {
        format!("http://127.0.0.1:{}/v1/messages", self.port)
    }

    pub fn requests(&self) -> Vec<Captured> {
        self.requests.lock().unwrap().clone()
    }
}

impl Drop for StandIn {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        if let Some(h) = self.handle.take() {
            let _ = h.join();
        }
    }
}

fn serve(
    mut stream: TcpStream,
    reply: Reply,
    requests: &Mutex<Vec<Captured>>,
    client_closed: &AtomicBool,
) {
    let _ = stream.set_nodelay(true);
    stream
        .set_read_timeout(Some(Duration::from_secs(10)))
        .unwrap();
    let mut buf = Vec::new();
    let mut tmp = [0u8; 8192];
    let head_end = loop {
        if let Some(i) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
            break i;
        }
        match stream.read(&mut tmp) {
            Ok(0) | Err(_) => return,
            Ok(n) => buf.extend_from_slice(&tmp[..n]),
        }
    };
    let head = String::from_utf8_lossy(&buf[..head_end]).into_owned();
    let length: usize = head
        .lines()
        .find_map(|l| {
            let (k, v) = l.split_once(':')?;
            k.trim()
                .eq_ignore_ascii_case("content-length")
                .then(|| v.trim().parse().ok())?
        })
        .unwrap_or(0);
    let mut body = buf[head_end + 4..].to_vec();
    while body.len() < length {
        match stream.read(&mut tmp) {
            Ok(0) | Err(_) => return,
            Ok(n) => body.extend_from_slice(&tmp[..n]),
        }
    }
    let body = serde_json::from_slice(&body).unwrap_or(Value::Null);
    requests.lock().unwrap().push(Captured { head, body });
    for part in reply {
        match part {
            Part::Bytes(bytes) => {
                if stream.write_all(&bytes).is_err() {
                    return;
                }
                let _ = stream.flush();
            }
            Part::Sleep(d) => std::thread::sleep(d),
            Part::Wait(gate) => {
                let _ = gate.recv();
            }
            Part::Hang => {
                stream
                    .set_read_timeout(Some(Duration::from_millis(50)))
                    .unwrap();
                let until = Instant::now() + Duration::from_secs(30);
                while Instant::now() < until {
                    match stream.read(&mut tmp) {
                        Ok(0) => {
                            client_closed.store(true, Ordering::SeqCst);
                            return;
                        }
                        Ok(_) => {}
                        Err(e)
                            if matches!(
                                e.kind(),
                                std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
                            ) => {}
                        Err(_) => {
                            client_closed.store(true, Ordering::SeqCst);
                            return;
                        }
                    }
                }
                return;
            }
        }
    }
    let _ = stream.shutdown(Shutdown::Both);
}

/// A provider for `server` with the synthetic key and short timeouts.
pub fn provider_for(url: &str) -> AnthropicProvider {
    AnthropicProvider::new(test_config(url), ApiKey::new(TEST_KEY).unwrap()).unwrap()
}

pub fn test_config(url: &str) -> AnthropicConfig {
    let mut config = AnthropicConfig::new("claude-test-model", 1024, 200_000);
    config.endpoint = url.into();
    config.allow_loopback_http = true;
    config.connect_timeout_ms = 5_000;
    config.idle_timeout_ms = 5_000;
    config.total_timeout_ms = 20_000;
    config
}

// --- responses -------------------------------------------------------------

pub const SSE_HEAD: &str =
    "HTTP/1.1 200 OK\r\ncontent-type: text/event-stream\r\ncache-control: no-cache\r\nconnection: close\r\n\r\n";

pub fn event(data: Value) -> String {
    format!(
        "event: {}\ndata: {}\n\n",
        data["type"].as_str().unwrap(),
        data
    )
}

pub fn message_start(usage: Value) -> String {
    event(json!({"type": "message_start", "message": {
        "id": "msg_test", "type": "message", "role": "assistant", "content": [],
        "model": "claude-test-model", "stop_reason": null, "stop_sequence": null,
        "usage": usage}}))
}

pub fn start_usage(input: u64) -> Value {
    json!({"input_tokens": input, "cache_creation_input_tokens": 7,
           "cache_read_input_tokens": 100, "output_tokens": 1})
}

pub fn text_block(index: u64, pieces: &[&str]) -> String {
    let mut s = event(json!({"type": "content_block_start", "index": index,
                             "content_block": {"type": "text", "text": ""}}));
    for p in pieces {
        s += &event(json!({"type": "content_block_delta", "index": index,
                           "delta": {"type": "text_delta", "text": p}}));
    }
    s + &event(json!({"type": "content_block_stop", "index": index}))
}

pub fn thinking_block(index: u64, signature: &str) -> String {
    event(json!({"type": "content_block_start", "index": index,
                 "content_block": {"type": "thinking", "thinking": "", "signature": ""}}))
        + &event(json!({"type": "content_block_delta", "index": index,
                        "delta": {"type": "thinking_delta", "thinking": ""}}))
        + &event(json!({"type": "content_block_delta", "index": index,
                        "delta": {"type": "signature_delta", "signature": signature}}))
        + &event(json!({"type": "content_block_stop", "index": index}))
}

pub fn tool_block(index: u64, id: &str, name: &str, json_pieces: &[&str]) -> String {
    let mut s = event(json!({"type": "content_block_start", "index": index,
                             "content_block": {"type": "tool_use", "id": id, "name": name, "input": {}}}));
    for p in json_pieces {
        s += &event(json!({"type": "content_block_delta", "index": index,
                           "delta": {"type": "input_json_delta", "partial_json": p}}));
    }
    s + &event(json!({"type": "content_block_stop", "index": index}))
}

pub fn message_end(stop_reason: &str, output: u64) -> String {
    event(json!({"type": "message_delta",
                 "delta": {"stop_reason": stop_reason, "stop_sequence": null},
                 "usage": {"output_tokens": output}}))
        + &event(json!({"type": "message_stop"}))
}

/// A whole streamed answer, sent in pieces of `chunk` bytes (0: at once).
pub fn sse_reply(body: &str, chunk: usize) -> Reply {
    let mut parts = vec![Part::Bytes(SSE_HEAD.as_bytes().to_vec())];
    if chunk == 0 {
        parts.push(Part::Bytes(body.as_bytes().to_vec()));
    } else {
        for piece in body.as_bytes().chunks(chunk) {
            parts.push(Part::Bytes(piece.to_vec()));
            parts.push(Part::Sleep(Duration::from_micros(200)));
        }
    }
    parts
}

/// A plain HTTP answer.
pub fn status_reply(status: &str, extra_headers: &str, body: &str) -> Reply {
    vec![Part::Bytes(
        format!(
            "HTTP/1.1 {status}\r\ncontent-type: application/json\r\ncontent-length: {}\r\n{extra_headers}connection: close\r\n\r\n{body}",
            body.len()
        )
        .into_bytes(),
    )]
}

pub fn api_error(kind: &str, message: &str) -> String {
    json!({"type": "error", "error": {"type": kind, "message": message},
           "request_id": "req_test"})
    .to_string()
}

/// All files of a session directory, concatenated.
pub fn dir_text(dir: &std::path::Path) -> String {
    let mut out = String::new();
    for entry in std::fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        // The lock file is locked while the session is open; it is empty.
        if path.is_file() && path.file_name().is_some_and(|n| n != "lock") {
            out += &String::from_utf8_lossy(&std::fs::read(&path).unwrap());
        }
    }
    out
}
