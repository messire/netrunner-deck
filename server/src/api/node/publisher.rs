//! Gives the node's records what differs in the tree
//! (docs/adr/0017-node-sync.md, "The tree"). The app thread owns the tree;
//! this thread asks it, and works only while somebody is subscribed.
//!
//! An event about one pane updates that pane's record alone, one about the
//! layout asks for a look at the whole (at most one a second), and the whole
//! is looked at every 15 s in any case, or less often when that is slow.

use std::collections::BTreeSet;
use std::sync::{Condvar, Mutex, MutexGuard, Once, PoisonError};
use std::time::{Duration, Instant};

use deck_agent::node::Change;
use deck_agent::tree::Tree;
use serde_json::{json, Value};

use super::hub;
use crate::api::schema::{EventData, EventEnvelope, Request};
use crate::api::server::dispatch_to_app_with_timeout;
use crate::api::{ApiRequestSender, EventHub};

/// How often the events are looked at.
const EVENTS_EVERY: Duration = Duration::from_millis(100);
/// Between two looks at the whole that events asked for, or after one that
/// failed.
const LAYOUT_EVERY: Duration = Duration::from_secs(1);
/// The look that nothing asked for ...
const WHOLE_EVERY: Duration = Duration::from_secs(15);
/// ... takes at most this part of the app thread's time.
const APP_SHARE: u32 = 100;
const APP_TIMEOUT: Duration = Duration::from_secs(5);
/// More panes at once, and one look at the whole costs less.
const MANY_PANES: usize = 32;

struct State {
    watchers: usize,
    /// Looks at the whole, by number: the newest one that began, the newest
    /// that a client waits for, and the newest that ended well.
    begun: u64,
    wanted: u64,
    done: u64,
    /// The panes a headless host runs in, by the last look.
    headless: Vec<String>,
}

static STATE: Mutex<State> = Mutex::new(State {
    watchers: 0,
    begun: 0,
    wanted: 0,
    done: 0,
    headless: Vec::new(),
});
static WAKE: Condvar = Condvar::new();

fn state() -> MutexGuard<'static, State> {
    STATE.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Somebody who wants the tree, until dropped.
pub(super) struct Watch {
    look: u64,
}

pub(super) fn watch() -> Watch {
    let mut state = state();
    state.watchers += 1;
    // One under way may have missed what happened just now.
    let look = state.begun + 1;
    state.wanted = look;
    WAKE.notify_all();
    Watch { look }
}

impl Watch {
    /// Whether the whole tree was looked at since this watch began.
    pub(super) fn looked(&self) -> bool {
        state().done >= self.look
    }
}

impl Drop for Watch {
    fn drop(&mut self) {
        state().watchers -= 1;
    }
}

pub(super) fn headless_panes() -> Vec<String> {
    state().headless.clone()
}

pub(super) fn start(api_tx: ApiRequestSender, events: EventHub) {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| {
        let publisher = Publisher {
            api_tx,
            events,
            tree: Tree::default(),
            seen: 0,
            layout: false,
            panes: BTreeSet::new(),
        };
        if let Err(err) =
            crate::thread_spawn::spawn_named("deck-node-tree", move || publisher.run())
        {
            tracing::error!(%err, "no thread for the tree of the node stream");
        }
    });
}

struct Publisher {
    api_tx: ApiRequestSender,
    events: EventHub,
    tree: Tree,
    /// The last event that was looked at.
    seen: u64,
    /// Something changed that only a look at the whole can tell.
    layout: bool,
    /// Panes that changed.
    panes: BTreeSet<String>,
}

impl Publisher {
    fn run(mut self) {
        let mut last = Instant::now();
        let mut pause = Duration::ZERO;
        let mut failed = false;
        loop {
            let wanted = {
                let mut state = state();
                while state.watchers == 0 {
                    state = WAKE.wait(state).unwrap_or_else(PoisonError::into_inner);
                }
                state.wanted > state.done
            };
            let since = last.elapsed();
            let due = if failed {
                since >= LAYOUT_EVERY
            } else {
                wanted || (self.layout && since >= LAYOUT_EVERY) || since >= pause
            };
            if due {
                let begun = Instant::now();
                failed = !self.look();
                last = Instant::now();
                pause = WHOLE_EVERY.max(begun.elapsed() * APP_SHARE);
            } else {
                self.read_events();
                self.look_at_panes();
            }
            let state = state();
            if failed || state.wanted <= state.done {
                let _ = WAKE.wait_timeout(state, EVENTS_EVERY);
            }
        }
    }

    /// One call of the app thread.
    fn ask(&self, method: &str, params: Value) -> Option<Value> {
        let request = json!({ "id": "deck-node", "method": method, "params": params });
        let request: Request = serde_json::from_value(request).ok()?;
        let reply = dispatch_to_app_with_timeout(request, &self.api_tx, Some(APP_TIMEOUT));
        let mut reply: Value = serde_json::from_str(&reply).ok()?;
        reply.get_mut("result").map(Value::take)
    }

    /// Looks at the whole tree; `false` when the app did not answer.
    fn look(&mut self) -> bool {
        let number = {
            let mut state = state();
            state.begun += 1;
            state.begun
        };
        // What happens from now on may or may not be in the reply: it is
        // read again as an event.
        self.seen = self.events.current_sequence();
        self.layout = false;
        self.panes.clear();
        let Some(reply) = self.ask("session.snapshot", json!({})) else {
            return false;
        };
        let Some(snapshot) = reply.get("snapshot") else {
            return false;
        };
        hub().tree(self.tree.full(snapshot));
        let headless = self.tree.panes(|pane| {
            pane["agent"] == deck_agent::AGENT_LABEL
                || pane["agent_session"]["source"] == deck_agent::SOURCE
        });
        {
            let mut state = state();
            state.done = number;
            state.headless = headless;
        }
        // Streams wait for the look itself, whatever it found.
        hub().poke();
        true
    }

    fn read_events(&mut self) {
        let Ok(events) = self.events.events_after_checked(self.seen) else {
            // More happened than is kept.
            self.seen = self.events.current_sequence();
            self.layout = true;
            return;
        };
        let mut changes: Vec<Change> = Vec::new();
        for (number, event) in events {
            self.seen = number;
            match self.read_event(event) {
                Some(more) => changes.extend(more),
                None => self.layout = true,
            }
        }
        hub().tree(changes);
    }

    /// What one event changes; `None`: look at the whole.
    fn read_event(&mut self, event: EventEnvelope) -> Option<Vec<Change>> {
        match event.data {
            EventData::PaneOutputChanged { .. } => Some(Vec::new()),
            EventData::PaneUpdated { pane } => {
                let info = serde_json::to_value(pane).ok()?;
                self.tree.pane(&info, None)
            }
            // They say only part of what there is to know of the pane.
            EventData::PaneAgentStatusChanged { pane_id, .. }
            | EventData::PaneAgentDetected { pane_id, .. } => {
                self.panes.insert(pane_id);
                Some(Vec::new())
            }
            EventData::WorkspaceUpdated { workspace }
            | EventData::WorkspaceMetadataUpdated { workspace } => {
                let info = serde_json::to_value(workspace).ok()?;
                self.tree.workspace(&info)
            }
            EventData::WorkspaceFocused { workspace_id } => {
                self.tree.workspace_focused(&workspace_id)
            }
            EventData::TabFocused {
                tab_id,
                workspace_id,
            } => self.tree.tab_focused(&workspace_id, &tab_id),
            EventData::PaneFocused { pane_id, .. } => self.tree.pane_focused(&pane_id),
            _ => None,
        }
    }

    fn look_at_panes(&mut self) {
        let panes = std::mem::take(&mut self.panes);
        if panes.len() > MANY_PANES {
            self.layout = true;
            return;
        }
        for id in panes {
            let info = self.ask("pane.get", json!({ "pane_id": id }));
            let agent = self.ask("agent.get", json!({ "target": id }));
            let name = agent.map_or(Value::Null, |a| a["agent"]["name"].clone());
            let changes = info
                .as_ref()
                .and_then(|i| i.get("pane"))
                .and_then(|info| self.tree.pane(info, Some(&name)));
            match changes {
                Some(changes) => hub().tree(changes),
                None => self.layout = true,
            }
        }
    }
}
