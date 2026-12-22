//! Orchestrators (ADR 0011): this server's store of MAIN flags, worker
//! events, turn results and cycle counters (`deck_agent::orchestra_store`),
//! kept next to the server's socket in `orchestra/` (pane ids repeat
//! between the servers of one machine). Limits: `<config>/orchestra.json`.
//!
//! `api/agent.rs` calls in here with its registry locked; nothing here
//! calls back into it.

use std::sync::{Mutex, MutexGuard, OnceLock, PoisonError};

use deck_agent::orchestra_store::Store;

/// The store, locked. Take it after the agent registry's lock, never
/// before.
pub(crate) fn store() -> Guard {
    static STORE: OnceLock<Mutex<Store>> = OnceLock::new();
    Guard(
        STORE
            .get_or_init(|| {
                let socket = crate::api::socket_path();
                Mutex::new(Store::open(
                    deck_agent::orchestra::dir(&socket),
                    crate::config::config_dir().join("orchestra.json"),
                    socket.with_file_name("work"),
                ))
            })
            .lock()
            .unwrap_or_else(PoisonError::into_inner),
    )
}

/// Logs a write the store could not make when it is let go.
pub(crate) struct Guard(MutexGuard<'static, Store>);

impl std::ops::Deref for Guard {
    type Target = Store;
    fn deref(&self) -> &Store {
        &self.0
    }
}

impl std::ops::DerefMut for Guard {
    fn deref_mut(&mut self) -> &mut Store {
        &mut self.0
    }
}

impl Drop for Guard {
    fn drop(&mut self) {
        if let Some(err) = self.0.error.take() {
            tracing::warn!(%err, "orchestration store");
        }
        if let Some(err) = self.0.reports.error.take() {
            tracing::warn!(%err, "worker reports");
        }
    }
}
