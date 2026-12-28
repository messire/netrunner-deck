//! Headless Claude sessions of deck-server (`deck.agent.*`,
//! docs/adr/0003-headless-claude.md): the calls that are not a command for a
//! chat. What Deck knows of the chats, the one on screen and the commands
//! that must not run twice are in `node/`.

use serde_json::Value;
use tauri::AppHandle;

/// `deck.agent.<method>` on the pane's server.
pub fn call(
    app: &AppHandle,
    server: Option<&str>,
    method: &str,
    params: Value,
) -> Result<Value, String> {
    const METHODS: &[&str] = &[
        "attach",
        "list",
        // Orchestrators (docs/adr/0011-orchestrators.md): flag a chat MAIN or not.
        "main",
        // Worker reports (docs/adr/0012-worker-reports.md): what is known of
        // them, the user's answer to one, its run closed and brought back.
        "reports",
        "reply",
        "run_close",
        "run_restore",
    ];
    if !METHODS.contains(&method) {
        return Err(format!("unknown agent method {method}"));
    }
    let rt = crate::servers::runtime_for(app, server)?;
    rt.agent_call(method, params).map_err(|e| e.to_string())
}
