//! What the webview calls. `server` as everywhere: none is the primary one.

use std::sync::Arc;

use serde_json::Value;
use tauri::{AppHandle, Emitter, Manager};

use super::ops::Outcome;
use super::told::Item;
use super::{Node, Nodes, Out};
use crate::blocking;

/// Deck's own window and its other parts.
pub struct Window(pub AppHandle);

impl Out for Window {
    fn emit(&self, event: &str, payload: Value) {
        if let Err(err) = self.0.emit(event, payload) {
            tracing::warn!(%err, event, "the webview was not told");
        }
    }

    fn names(&self, tabs: &[Value], panes: &[Value]) {
        self.0
            .state::<crate::archive::Store>()
            .learn_names(tabs, panes);
    }
}

fn node(app: &AppHandle, server: Option<String>) -> Result<Arc<Node>, String> {
    let primary = || app.state::<crate::servers::Registry>().primary_id();
    let id = server
        .filter(|s| !s.is_empty())
        .or_else(primary)
        .ok_or("no server is connected")?;
    app.state::<Nodes>()
        .get(&id)
        .ok_or_else(|| format!("server {id} is not connected"))
}

/// Everything known of all connected servers, without the network.
#[tauri::command]
pub async fn node_state(app: AppHandle) -> Result<Vec<Value>, String> {
    blocking(move || Ok(app.state::<Nodes>().state())).await
}

/// The webview has drawn event `n` of `server`: it may get the next.
#[tauri::command]
pub async fn node_ack(app: AppHandle, server: String, n: u64) {
    if let Some(node) = app.state::<Nodes>().get(&server) {
        node.ack(n);
    }
}

/// The user knows of these.
#[tauri::command]
pub async fn node_told(app: AppHandle, server: String, items: Vec<Item>) -> Result<(), String> {
    blocking(move || {
        if let Some(node) = app.state::<Nodes>().get(&server) {
            node.told(&items);
        }
        Ok(())
    })
    .await
}

/// The slash commands or models an agent's record names by `hash`.
#[tauri::command]
pub async fn node_dir(
    app: AppHandle,
    server: Option<String>,
    hash: String,
) -> Result<Value, String> {
    blocking(move || {
        let dir = node(&app, server)?.directory(&hash);
        dir.map_err(|e| e.to_string())
    })
    .await
}

/// The whole of an open request that says `more`.
#[tauri::command]
pub async fn node_ask(
    app: AppHandle,
    server: Option<String>,
    pane_id: String,
    request_id: String,
) -> Result<Value, String> {
    blocking(move || {
        let ask = node(&app, server)?.ask(&pane_id, &request_id);
        ask.map_err(|e| e.to_string())
    })
    .await
}

/// `deck.agent.<method>` (send, respond, interrupt, set, resume, rewind,
/// restart) for a pane, with what became of it.
#[tauri::command]
pub async fn node_command(
    app: AppHandle,
    server: Option<String>,
    pane_id: String,
    method: String,
    params: Value,
) -> Result<Outcome, String> {
    blocking(move || Ok(node(&app, server)?.command(&pane_id, &method, params))).await
}

/// What became of a message the server took; `null`: it cannot say.
#[tauri::command]
pub async fn node_fate(
    app: AppHandle,
    server: Option<String>,
    pane_id: String,
    uuid: String,
) -> Result<Option<Value>, String> {
    blocking(move || {
        let fate = node(&app, server)?.fate(&pane_id, &uuid);
        fate.map_err(|e| e.to_string())
    })
    .await
}

// The next three only change memory, and run in the order they were called in:
// a chat that was left must not come back over the one chosen after it.

/// Follow this chat, and no other any more. Returns the number of its events.
#[tauri::command]
pub fn chat_open(app: AppHandle, server: Option<String>, pane_id: String) -> Result<u64, String> {
    let node = node(&app, server)?;
    Ok(app.state::<Nodes>().chats.open(node, &pane_id))
}

#[tauri::command]
pub fn chat_close(app: AppHandle, gen: u64) {
    app.state::<Nodes>().chats.close(gen);
}

/// The webview has drawn event `n` of chat `gen`.
#[tauri::command]
pub fn chat_ack(app: AppHandle, gen: u64, n: u64) {
    app.state::<Nodes>().chats.ack(gen, n);
}
