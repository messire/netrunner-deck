//! The chat on screen (docs/adr/0017-node-sync.md, "The chat on screen"):
//! the one stream with the details of a chat. Opening another ends it at
//! once, and nothing of it reaches the webview after that.
//!
//! The webview confirms each [`EVENT`]; what comes meanwhile goes out
//! together. When it is slow for long the stream is not read any more: the
//! server's queue overflows and it sends a snapshot, instead of all that was
//! missed.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, PoisonError};
use std::time::{Duration, Instant};

use serde_json::{json, Value};

use super::fold::{text, Kind};
use super::run::{backoff, Watchdog};
use super::{lock, not_here, Leash, Node, Way};
use crate::herdr::HerdrError;

/// `{gen, n, server, pane_id, older, lines}`: lines of `deck.agent.chat`, or
/// with `older` of `deck.agent.subscribe`; and of Deck's own
/// `deck.chat.link {error}` when the stream broke (it is opened again),
/// `deck.chat.absent {}` when the server answers but the chat's host is not
/// there yet (asked again too) and `deck.chat.closed {}` when it is over.
pub const EVENT: &str = "deck://chat";

/// Lines that wait for the webview.
const MOST_BYTES: usize = 256 * 1024;
const LONGEST_PAUSE: Duration = Duration::from_secs(10);
/// While it waits to try again: how often it looks whether the node is back.
const LOOK: Duration = Duration::from_millis(100);

/// The server's `agent_not_found`; the code does not come through [`HerdrError`].
fn is_absent(err: &HerdrError) -> bool {
    matches!(err, HerdrError::Api { message, .. } if message.contains("no headless agent"))
}

/// The one that is open.
#[derive(Default)]
pub struct Chats {
    open: Mutex<Option<Arc<Chat>>>,
    /// Counts the chats that were opened.
    gen: AtomicU64,
}

struct Chat {
    gen: u64,
    node: Arc<Node>,
    pane: String,
    leash: Leash,
    pending: Mutex<Pending>,
    changed: Condvar,
}

#[derive(Default)]
struct Pending {
    lines: Vec<Value>,
    bytes: usize,
    older: bool,
    n: u64,
    /// The webview has yet to confirm event `n`.
    waits: bool,
    over: bool,
}

/// Where the stream goes on after a break.
#[derive(Default)]
struct Cursor {
    epoch: Option<String>,
    seq: Option<u64>,
}

impl Cursor {
    fn is(&mut self, epoch: Option<&str>) {
        if self.epoch.as_deref() != epoch {
            self.epoch = epoch.map(str::to_string);
            self.seq = None;
        }
    }

    fn see(&mut self, line: &Value) {
        let data = &line["data"];
        let seq = data.get("seq").and_then(Value::as_u64);
        match text(line, "event") {
            Some("deck.chat.snapshot") => {
                self.epoch = text(data, "epoch").map(str::to_string);
                self.seq = seq;
            }
            Some("deck.chat.event") => self.seq = self.seq.max(seq),
            Some("deck.agent.event") => {
                if let Some(epoch) = text(data, "epoch") {
                    self.is(Some(epoch));
                }
                self.seq = self.seq.max(seq);
            }
            Some("deck.agent.reset") => {
                self.is(text(data, "epoch"));
                self.seq = None;
            }
            Some(_) => {}
            None => {
                if let Some(epoch) = line.pointer("/result/epoch").and_then(Value::as_str) {
                    self.is(Some(epoch));
                }
            }
        }
    }

    fn params(&self, pane: &str) -> Value {
        json!({ "pane_id": pane, "epoch": self.epoch, "after_seq": self.seq })
    }
}

impl Chats {
    /// Shows `pane`, instead of the one before. Its events have the number
    /// this returns.
    pub fn open(&self, node: Arc<Node>, pane: &str) -> u64 {
        let gen = self.gen.fetch_add(1, Ordering::Relaxed) + 1;
        let chat = Arc::new(Chat {
            gen,
            node,
            pane: pane.into(),
            leash: Leash::default(),
            pending: Mutex::default(),
            changed: Condvar::new(),
        });
        let before = lock(&self.open).replace(chat.clone());
        if let Some(before) = before {
            before.close();
        }
        let tells = chat.clone();
        std::thread::spawn(move || tells.tell_webview());
        std::thread::spawn(move || chat.read());
        gen
    }

    fn close_if(&self, this: impl Fn(&Chat) -> bool) {
        let chat = {
            let mut open = lock(&self.open);
            open.take_if(|c| this(c))
        };
        if let Some(chat) = chat {
            chat.close();
        }
    }

    pub fn close(&self, gen: u64) {
        self.close_if(|c| c.gen == gen);
    }

    /// The server was disconnected.
    pub fn leave(&self, node: &Arc<Node>) {
        self.close_if(|c| Arc::ptr_eq(&c.node, node));
    }

    /// The webview has drawn event `n` of chat `gen`.
    pub fn ack(&self, gen: u64, n: u64) {
        let chat = lock(&self.open).clone();
        if let Some(chat) = chat.filter(|c| c.gen == gen) {
            let mut pending = lock(&chat.pending);
            pending.waits &= pending.n != n;
            chat.changed.notify_all();
        }
    }
}

impl Chat {
    /// Nothing of it is emitted once this returns.
    fn close(&self) {
        lock(&self.pending).over = true;
        self.changed.notify_all();
        self.leash.end();
    }

    fn tell_webview(&self) {
        let mut pending = lock(&self.pending);
        loop {
            pending = self
                .changed
                .wait_while(pending, |p| !p.over && (p.waits || p.lines.is_empty()))
                .unwrap_or_else(PoisonError::into_inner);
            if pending.over {
                return;
            }
            pending.n += 1;
            pending.waits = true;
            pending.bytes = 0;
            let lines = std::mem::take(&mut pending.lines);
            let event = json!({
                "gen": self.gen, "n": pending.n, "server": self.node.server,
                "pane_id": self.pane, "older": pending.older, "lines": lines,
            });
            // Under the lock, so that `close` is a promise.
            self.node.out.emit(EVENT, event);
            self.changed.notify_all();
        }
    }

    /// Waits while the webview has too much to do; `false`: the chat is closed.
    fn push(&self, line: Value, older: bool) -> bool {
        let anew = older != lock(&self.pending).older
            || (text(&line, "event") == Some("deck.chat.snapshot")
                && line["data"]["resumed"] != true);
        let bytes = line.to_string().len();
        let mut pending = lock(&self.pending);
        if anew {
            // It has all that the waiting lines would say.
            pending.lines.clear();
            pending.bytes = 0;
            pending.older = older;
        }
        pending = self
            .changed
            .wait_while(pending, |p| !p.over && p.bytes > MOST_BYTES)
            .unwrap_or_else(PoisonError::into_inner);
        if pending.over {
            return false;
        }
        pending.bytes += bytes;
        pending.lines.push(line);
        self.changed.notify_all();
        true
    }

    fn read(&self) {
        let mut cursor = Cursor::default();
        let mut was_older = false;
        // The server has just said that it has no `deck.agent.chat`.
        let mut has_none = false;
        let mut tries = 0;
        while let Some(cancel) = self.leash.next() {
            let older = has_none || self.node.way() == Way::Older;
            let was_there = self.node.answers();
            if older != was_older {
                cursor = Cursor::default();
                was_older = older;
            }
            let method = if older {
                "deck.agent.subscribe"
            } else {
                "deck.agent.chat"
            };
            // (Only the new stream has a heartbeat.)
            let dog = (!older).then(|| Watchdog::new(cancel.clone(), self.node.pace.silence));
            let params = cursor.params(&self.pane);
            let mut heard = false;
            let mut take = |line: Value| {
                cursor.see(&line);
                heard |= line.get("event").is_some();
                text(&line, "event") == Some("deck.chat.heartbeat") || self.push(line, older)
            };
            let result = self
                .node
                .wire
                .stream(method, params, &cancel, &mut |line| match &dog {
                    Some(dog) => dog.line(|| take(line)),
                    None => take(line),
                });
            if heard {
                tries = 0;
            }
            if let Err(err) = &result {
                if !older && not_here(err) == Some(Way::Older) {
                    has_none = true;
                    continue;
                }
            }
            has_none = false;
            if self.leash.ended() {
                return;
            }
            if self.pane_is_closed() {
                self.push(json!({ "event": "deck.chat.closed", "data": {} }), older);
                return;
            }
            let absent = result.as_ref().is_err_and(is_absent);
            let error = match result {
                _ if dog.as_ref().is_some_and(Watchdog::fired) => "the server says nothing".into(),
                Ok(()) => "the stream ended".into(),
                Err(err) => err.to_string(),
            };
            let line = if absent {
                json!({ "event": "deck.chat.absent", "data": {} })
            } else {
                json!({ "event": "deck.chat.link", "data": { "error": error } })
            };
            if !self.push(line, older) {
                return;
            }
            let back = self.pause(backoff(tries).min(LONGEST_PAUSE), was_there);
            tries = if back { 0 } else { tries + 1 };
        }
    }

    fn pane_is_closed(&self) -> bool {
        let state = lock(&self.node.state);
        let pane = (Kind::Pane, self.pane.clone());
        state.fold.live() && !state.fold.tree().contains_key(&pane)
    }

    /// Waits for at most `timeout`; `true`: the node was gone and is back, so
    /// that the break is not shown for longer than it lasts. `there`: whether
    /// the node was there when the stream that broke was opened.
    fn pause(&self, timeout: Duration, mut there: bool) -> bool {
        let until = Instant::now() + timeout;
        let mut pending = lock(&self.pending);
        while !pending.over {
            let now = self.node.answers();
            if now && !there {
                return true;
            }
            there = now;
            let left = until.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return false;
            }
            pending = self
                .changed
                .wait_timeout(pending, left.min(LOOK))
                .unwrap_or_else(PoisonError::into_inner)
                .0;
        }
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_broken_stream_goes_on_where_it_was() {
        let mut c = Cursor::default();
        assert_eq!(
            c.params("p"),
            json!({ "pane_id": "p", "epoch": null, "after_seq": null })
        );
        c.see(&json!({ "id": "c", "result": { "protocol": 1, "pane_id": "p" } }));
        c.see(&json!({ "event": "deck.chat.snapshot", "data": { "epoch": "h1", "seq": 7, "resumed": false } }));
        c.see(&json!({ "event": "deck.chat.event", "data": { "seq": 9, "msg": {} } }));
        assert_eq!(
            c.params("p"),
            json!({ "pane_id": "p", "epoch": "h1", "after_seq": 9 })
        );
        // A new host counts anew.
        c.see(&json!({ "event": "deck.chat.snapshot", "data": { "epoch": "h2", "seq": 2, "resumed": false } }));
        assert_eq!(
            c.params("p"),
            json!({ "pane_id": "p", "epoch": "h2", "after_seq": 2 })
        );
    }

    #[test]
    fn so_does_the_one_of_an_older_server() {
        let mut c = Cursor::default();
        c.see(&json!({ "id": "s", "result": { "epoch": "e1" } }));
        let event = |epoch: &str, seq: u64| json!({ "event": "deck.agent.event", "data": { "epoch": epoch, "seq": seq, "msg": {} } });
        c.see(&event("e1", 4));
        c.see(&event("e1", 3));
        assert_eq!(c.params("p")["after_seq"], 4);
        c.see(&json!({ "event": "deck.agent.reset", "data": { "epoch": "e2" } }));
        assert_eq!(
            c.params("p"),
            json!({ "pane_id": "p", "epoch": "e2", "after_seq": null })
        );
        c.see(&event("e3", 1));
        assert_eq!(
            c.params("p"),
            json!({ "pane_id": "p", "epoch": "e3", "after_seq": 1 })
        );
    }
}
