//! Orchestrators (ADR 0011): this server's store of MAIN flags, worker
//! events, turn results and cycle counters (`deck_agent::orchestra_store`),
//! kept next to the server's socket in `orchestra/` (pane ids repeat
//! between the servers of one machine). Limits: `<config>/orchestra.json`.
//!
//! `api/agent.rs` calls in here with its registry locked; nothing here
//! calls back into it. So nothing is written meanwhile: a change notes the
//! files, and a thread ([`start`]) writes them, or whoever must know that they
//! are there ([`flush`]).

use std::io;
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError};

use deck_agent::disk::Disk;
use deck_agent::orchestra_store::Store;

/// The store, locked. Take it after the agent registry's lock, never
/// before.
pub(crate) fn store() -> MutexGuard<'static, Store> {
    static STORE: OnceLock<Mutex<Store>> = OnceLock::new();
    STORE
        .get_or_init(|| {
            let socket = crate::api::socket_path();
            Mutex::new(Store::open(
                deck_agent::orchestra::dir(&socket),
                crate::config::config_dir().join("orchestra.json"),
                socket.with_file_name("work"),
                Arc::clone(disk()),
            ))
        })
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
}

/// Where the store writes.
pub(crate) fn disk() -> &'static Arc<Disk> {
    static DISK: OnceLock<Arc<Disk>> = OnceLock::new();
    DISK.get_or_init(|| {
        let disk = Disk::default();
        disk.write_later();
        Arc::new(disk)
    })
}

/// All that was noted is on disk when this returns. Never with the registry or
/// the store held: what waited for the disk takes them.
pub(crate) fn flush() {
    for err in disk().flush() {
        tracing::warn!(%err, "orchestration store");
    }
}

/// The thread that writes what nobody waits for. (It does not open the store.)
pub(crate) fn start() -> io::Result<()> {
    crate::thread_spawn::spawn_named("deck-journal", || loop {
        disk().wait();
        flush();
    })?;
    Ok(())
}
