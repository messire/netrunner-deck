//! `deck.agent.chat {pane_id, epoch?, after_seq?}`: the chat on screen
//! (docs/adr/0017-node-sync.md). `{protocol, pane_id}`, then
//! `deck.chat.snapshot {pane_id, epoch, seq, resumed, meter, events}`: the
//! turn so far, as `{seq, msg}` each; then `deck.chat.event {seq, msg}` for
//! what comes after `seq`. With `resumed` the events are those after
//! `after_seq`, and what the client has stays. A new snapshot comes when a
//! new host took the pane, or when the client fell behind; and
//! `deck.chat.heartbeat {}` after 15 s without a line. The connection ends
//! when the pane is closed; for a pane without an agent (its host may have yet
//! to come back) the answer is `agent_not_found`. What an event keeps is
//! decided by `deck_agent::chat`.

use std::io;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::time::Instant;

use deck_agent::chat::{snapshot, Queue};
use deck_agent::tally;
use serde_json::json;

use super::{no_agent, registry, reply_line, QUEUED, QUEUED_LINES};
use crate::api::node::{Open, HEARTBEAT, PEER_CHECK};
use crate::ipc::{local_stream_peer_closed, set_local_stream_polling, LocalStream};

/// Open chats: with none an event needs no line.
static WATCHERS: AtomicUsize = AtomicUsize::new(0);

pub(super) fn any() -> bool {
    WATCHERS.load(Ordering::Relaxed) > 0
}

/// One client that has a chat on screen.
#[derive(Default)]
pub(super) struct Watcher {
    queue: Mutex<Queue>,
    wake: Condvar,
    closed: AtomicBool,
}

impl Watcher {
    fn queue(&self) -> MutexGuard<'_, Queue> {
        self.queue.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Changes the queue, and what is counted of it.
    fn change<T>(&self, change: impl FnOnce(&mut Queue) -> T) -> T {
        let mut queue = self.queue();
        let (bytes, lines) = (queue.bytes(), queue.len());
        let out = change(&mut queue);
        QUEUED.fetch_add(queue.bytes(), Ordering::Relaxed);
        QUEUED.fetch_sub(bytes, Ordering::Relaxed);
        QUEUED_LINES.fetch_add(queue.len(), Ordering::Relaxed);
        QUEUED_LINES.fetch_sub(lines, Ordering::Relaxed);
        tally::note(std::mem::take(&mut queue.tally));
        out
    }

    pub(super) fn push(&self, line: Arc<str>) {
        self.change(|q| q.push(line));
        self.wake.notify_one();
    }

    /// Its pane is gone.
    pub(super) fn close(&self) {
        self.closed.store(true, Ordering::Relaxed);
        self.wake.notify_one();
    }

    /// It is sent a snapshot next.
    pub(super) fn renew(&self) {
        self.change(Queue::renew);
        self.wake.notify_one();
    }
}

/// The watcher is there while this is.
struct Watching<'a> {
    pane_id: &'a str,
    watcher: Arc<Watcher>,
}

impl<'a> Watching<'a> {
    /// `None`: no host was ever connected there.
    fn new(pane_id: &'a str) -> Option<Watching<'a>> {
        let mut reg = registry();
        let agent = reg.get_mut(pane_id).filter(|a| !a.epoch.is_empty())?;
        let watcher = Arc::new(Watcher::default());
        watcher.renew();
        agent.watchers.push(Arc::clone(&watcher));
        WATCHERS.fetch_add(1, Ordering::Relaxed);
        Some(Watching { pane_id, watcher })
    }

    /// What a snapshot is made of, with nothing in the queue that it has.
    fn snapshot(&self, from: Option<(String, u64)>) -> Option<String> {
        let (epoch, seq, entries, resumed, meter) = {
            let reg = registry();
            let agent = reg.get(self.pane_id)?;
            self.watcher.change(|q| {
                q.renew();
                q.stale = false;
            });
            let after = from
                .filter(|(epoch, seq)| *epoch == agent.epoch && agent.backlog.has_all_after(*seq))
                .map(|(_, seq)| seq);
            (
                agent.epoch.clone(),
                agent.last_seq.unwrap_or(0),
                agent.backlog.since(after),
                after.is_some(),
                agent.tracker.meter.to_json(agent.tracker.model.as_deref()),
            )
        };
        let data = json!({
            "pane_id": self.pane_id, "epoch": epoch, "seq": seq, "resumed": resumed,
            "meter": meter, "events": snapshot(&entries),
        });
        Some(json!({ "event": "deck.chat.snapshot", "data": data }).to_string())
    }
}

impl Drop for Watching<'_> {
    fn drop(&mut self) {
        if let Some(agent) = registry().get_mut(self.pane_id) {
            agent.watchers.retain(|w| !Arc::ptr_eq(w, &self.watcher));
        }
        self.watcher.change(Queue::renew);
        WATCHERS.fetch_sub(1, Ordering::Relaxed);
    }
}

pub(super) fn chat(
    id: &str,
    pane_id: &str,
    mut from: Option<(String, u64)>,
    stream: &mut LocalStream,
    running: &AtomicBool,
) -> io::Result<()> {
    let open = Open::new();
    set_local_stream_polling(stream, false)?;
    let Some(watching) = Watching::new(pane_id) else {
        let none = reply_line(id, Err(no_agent(pane_id)));
        return open.send(stream, none, Instant::now(), running);
    };
    let head = json!({ "id": id, "result": { "protocol": 1, "pane_id": pane_id } });
    open.send(stream, head.to_string(), Instant::now(), running)?;
    let (mut said, mut checked) = (Instant::now(), Instant::now());
    let watcher = &watching.watcher;
    while running.load(Ordering::Relaxed) && !watcher.closed.load(Ordering::Relaxed) {
        let (stale, line) = watcher.change(|q| (q.stale, q.pop()));
        let line = if stale {
            let line = watching.snapshot(from.take());
            line.map(|l| (Instant::now(), l))
        } else {
            line.map(|(since, l)| (since, l.to_string()))
        };
        if let Some((since, line)) = line {
            open.send(stream, line, since, running)?;
            said = Instant::now();
            continue;
        }
        if said.elapsed() >= HEARTBEAT {
            let beat = json!({ "event": "deck.chat.heartbeat", "data": {} });
            open.send(stream, beat.to_string(), Instant::now(), running)?;
            said = Instant::now();
        }
        if checked.elapsed() >= PEER_CHECK {
            if local_stream_peer_closed(stream)? {
                break;
            }
            checked = Instant::now();
        }
        let queue = watcher.queue();
        if !queue.stale && queue.bytes() == 0 {
            let _ = watcher.wake.wait_timeout(queue, PEER_CHECK);
        }
    }
    Ok(())
}
