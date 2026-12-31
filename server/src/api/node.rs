//! `deck.agent.node`: one stream for the whole node
//! (docs/adr/0017-node-sync.md). What is sent, and in which order, is
//! `deck_agent::node`; here are its threads, sockets and what it waits for.
//!
//! * `{protocol, epoch?, cursor?, digest?}` → `{protocol, node_id, epoch,
//!   ops, mode, features, now}`, then `deck.node.batch {to, items, more?}`,
//!   `deck.node.live {rev}` each time the client has everything, and
//!   `deck.node.heartbeat {rev}` after 15 s without a line.
//! * The agents' records come from `api/agent.rs`, those of the tree from
//!   [`publisher`].
//!
//! Its connection has no write deadline: a client that reads slowly is
//! wanted (flow control), and holds nothing but its own thread.

use std::io;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::OnceLock;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use deck_agent::node::{Hub, Ready, Step, Stream};
use deck_agent::tally;
use serde_json::{json, Value};

use crate::api::health::Client;
use crate::api::{ApiRequestSender, EventHub};
use crate::ipc::{
    local_stream_peer_closed, set_local_stream_polling, write_patiently, LocalStream,
};

mod publisher;

/// A stream says that it is there after this long without a line.
pub(super) const HEARTBEAT: Duration = Duration::from_secs(15);
/// How often a waiting stream looks whether its client is still there.
pub(super) const PEER_CHECK: Duration = Duration::from_secs(1);
/// So long after its start a server waits for the hosts of its panes: they
/// try every second.
const HOSTS_RETURN: Duration = Duration::from_secs(5);

static STARTED: OnceLock<Instant> = OnceLock::new();
/// Open `deck.agent.node` and `deck.agent.chat` connections.
static STREAMS: AtomicUsize = AtomicUsize::new(0);

pub(crate) fn hub() -> &'static Hub {
    static HUB: OnceLock<Hub> = OnceLock::new();
    HUB.get_or_init(|| Hub::new(node_id(), crate::new_session_id()))
}

/// This node's own name, kept beside the socket: one machine may run
/// several servers, whose pane ids repeat.
fn node_id() -> String {
    let path = crate::api::socket_path().with_file_name("node-id");
    if let Some(kept) = std::fs::read_to_string(&path)
        .ok()
        .map(|id| id.trim().to_string())
        .filter(|id| deck_agent::valid_session_id(id))
    {
        return kept;
    }
    let new = crate::new_session_id();
    if let Err(err) = std::fs::write(&path, &new) {
        // Clients take it for another node after the next start.
        tracing::warn!(path = %path.display(), %err, "the node's id could not be kept");
    }
    new
}

/// The API server starts.
pub(super) fn start(api_tx: &ApiRequestSender, events: &EventHub) {
    STARTED.get_or_init(Instant::now);
    // (Its file is read here, not under a lock by the first agent.)
    hub();
    publisher::start(api_tx.clone(), events.clone());
    if let Some(path) = std::env::var_os("DECK_SYNC_STATS") {
        write_stats(path.into());
    }
}

/// For the bench: how long the locks are held and what waits for clients,
/// written every second. Numbers only.
fn write_stats(path: PathBuf) {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        deck_agent::hold::measure();
        let spawned = crate::thread_spawn::spawn_named("deck-stats", move || loop {
            let stats = json!({
                "registry": super::agent::registry_stats(),
                "node": hub().stats(),
                "streams": STREAMS.load(Ordering::Relaxed),
                "queued_bytes": super::agent::queued_bytes(),
            });
            let _ = std::fs::write(&path, stats.to_string());
            std::thread::sleep(Duration::from_secs(1));
        });
        if let Err(err) = spawned {
            tracing::warn!(%err, "no statistics for the bench");
        }
    });
}

/// Counts a stream while it is open, and sends its lines.
pub(super) struct Open {
    client: Client,
}

impl Open {
    pub(super) fn new() -> Open {
        STREAMS.fetch_add(1, Ordering::Relaxed);
        Open {
            client: Client::new(),
        }
    }

    /// `since`: when what is in the line began to wait.
    pub(super) fn send(
        &self,
        stream: &mut LocalStream,
        line: String,
        since: Instant,
        running: &AtomicBool,
    ) -> io::Result<()> {
        let _writes = self.client.writes(since, line.len(), None);
        send(stream, line, running)
    }
}

impl Drop for Open {
    fn drop(&mut self) {
        STREAMS.fetch_sub(1, Ordering::Relaxed);
    }
}

/// Whether the hosts of this server's panes are back, or had their time. An
/// agent counts once its record is there: the host has said all it kept.
fn hosts_are_back() -> bool {
    let since = STARTED.get_or_init(Instant::now).elapsed();
    since >= HOSTS_RETURN
        || publisher::headless_panes()
            .iter()
            .all(|p| hub().has_agent(p))
}

fn send(stream: &mut LocalStream, mut line: String, running: &AtomicBool) -> io::Result<()> {
    line.push('\n');
    write_patiently(stream, line.as_bytes(), || running.load(Ordering::Relaxed))
}

pub(super) fn stream(
    id: &str,
    params: &Value,
    ops: u64,
    stream: &mut LocalStream,
    running: &AtomicBool,
) -> io::Result<()> {
    let open = Open::new();
    set_local_stream_polling(stream, false)?;
    // From here on the tree is looked at; `live` waits for one look that
    // began after this.
    let watch = publisher::watch();
    let hub = hub();
    let _joined = hub.joined();
    let (mut position, mut head) = Stream::open(hub, params, ops);
    // `last_reply.at` is by this clock, and the client's may be another.
    let now = SystemTime::now().duration_since(UNIX_EPOCH);
    head["now"] = json!(now.map_or(0, |t| t.as_millis() as u64));
    let head = json!({ "id": id, "result": head });
    open.send(stream, head.to_string(), Instant::now(), running)?;
    let (mut said, mut checked) = (Instant::now(), Instant::now());
    while running.load(Ordering::Relaxed) {
        let seen = hub.seen();
        let ready = Ready {
            tree: watch.looked(),
            hosts: hosts_are_back(),
        };
        let had = position.had();
        let step = position.step(hub, ready);
        tally::note(std::mem::take(&mut position.tally));
        match step {
            Step::Line(line) => {
                let since = position.since();
                let _writes = open.client.writes(since, line.len(), Some(had));
                send(stream, line, running)?;
                said = Instant::now();
            }
            Step::Lost => break,
            Step::Wait => {
                if said.elapsed() >= HEARTBEAT {
                    let beat =
                        json!({ "event": "deck.node.heartbeat", "data": { "rev": hub.rev() } });
                    open.send(stream, beat.to_string(), Instant::now(), running)?;
                    said = Instant::now();
                }
                if checked.elapsed() >= PEER_CHECK {
                    if local_stream_peer_closed(stream)? {
                        break;
                    }
                    checked = Instant::now();
                }
                hub.wait(seen, PEER_CHECK);
            }
        }
    }
    Ok(())
}
