//! Waits for the child processes of the panes.
//!
//! Not with a thread for each: tokio has 512 threads for blocking work, and
//! the end of pane 513 would be seen when one of the first has gone.

use std::sync::atomic::AtomicBool;
use std::sync::Arc;

use portable_pty::Child;
use tokio::sync::mpsc;
use tracing::error;

use crate::events::AppEvent;
use crate::layout::PaneId;
use crate::platform::ChildExitReason;

/// Sends `PaneDied` once `child` has ended. `reaped` is set before: from then
/// on its PID may be another's.
pub(super) fn watch(
    pane_id: PaneId,
    child: Box<dyn Child + Send + Sync>,
    reaped: Arc<AtomicBool>,
    events: mpsc::Sender<AppEvent>,
) -> std::io::Result<()> {
    system::watch(pane_id, child, reaped, events)
}

fn reason_of(pane_id: PaneId, ended: std::io::Result<portable_pty::ExitStatus>) -> ChildExitReason {
    match ended {
        Ok(status) => {
            let reason = crate::platform::classify_child_exit(&status);
            crate::logging::pane_exited(pane_id.raw(), &format!("{status:?}"));
            reason
        }
        Err(err) => {
            crate::logging::pane_exit_failed(pane_id.raw(), &err.to_string());
            ChildExitReason::WaitFailed
        }
    }
}

fn not_told(pane_id: PaneId, err: &dyn std::fmt::Display) {
    error!(pane = pane_id.raw(), %err, "failed to send PaneDied event");
}

/// On `SIGCHLD` all children are asked, by one task.
#[cfg(unix)]
mod system {
    use std::collections::HashMap;
    use std::sync::{Mutex, PoisonError};
    use std::time::Duration;

    use deck_agent::reaper::{self, Reaper};
    use tokio::runtime::{Handle, Id};
    use tokio::signal::unix::{signal, SignalKind};

    use super::*;

    /// Should a signal be missed.
    const LOOK: Duration = Duration::from_secs(5);
    /// The same without signals.
    const LOOK_ALWAYS: Duration = Duration::from_millis(250);
    /// Between two rounds: whoever closes a pane waits for its flag. When a
    /// round takes long, for thousands of panes, so does the pause.
    const PAUSE: Duration = Duration::from_millis(1);

    type End = (PaneId, ChildExitReason, mpsc::Sender<AppEvent>);
    type Waited = reaper::Child<End>;

    /// The task of each runtime (the server has one).
    static TASKS: Mutex<Option<HashMap<Id, mpsc::UnboundedSender<Waited>>>> = Mutex::new(None);

    pub(super) fn watch(
        pane_id: PaneId,
        mut child: Box<dyn Child + Send + Sync>,
        reaped: Arc<AtomicBool>,
        events: mpsc::Sender<AppEvent>,
    ) -> std::io::Result<()> {
        let ended = move || {
            let ended = child.try_wait().transpose()?;
            Some((pane_id, reason_of(pane_id, ended), events.clone()))
        };
        let child = Waited {
            ended: Box::new(ended),
            reaped,
        };
        let runtime = Handle::current();
        let mut tasks = TASKS.lock().unwrap_or_else(PoisonError::into_inner);
        let tasks = tasks.get_or_insert_default();
        let child = match tasks.get(&runtime.id()) {
            Some(task) => match task.send(child) {
                Ok(()) => return Ok(()),
                Err(mpsc::error::SendError(child)) => child,
            },
            None => child,
        };
        let (task, new) = mpsc::unbounded_channel();
        let _ = task.send(child);
        runtime.spawn(wait_for_all(new));
        tasks.retain(|_, task| !task.is_closed());
        tasks.insert(runtime.id(), task);
        Ok(())
    }

    async fn wait_for_all(mut new: mpsc::UnboundedReceiver<Waited>) {
        let mut signals = signal(SignalKind::child())
            .inspect_err(|err| error!(%err, "no SIGCHLD; looking for ended panes instead"))
            .ok();
        let look = if signals.is_some() { LOOK } else { LOOK_ALWAYS };
        // Whoever takes the events may be slow; the flags must not wait.
        let (tell, mut ends) = mpsc::unbounded_channel::<End>();
        tokio::spawn(async move {
            while let Some((pane_id, exit_reason, events)) = ends.recv().await {
                let died = AppEvent::PaneDied {
                    pane_id,
                    exit_reason,
                };
                if let Err(err) = events.send(died).await {
                    not_told(pane_id, &err);
                }
            }
        });
        let mut reaper = Reaper::default();
        loop {
            let signal = async {
                match &mut signals {
                    Some(signals) => signals.recv().await,
                    None => std::future::pending().await,
                }
            };
            tokio::select! {
                child = new.recv() => match child {
                    Some(child) => {
                        if let Some(end) = reaper.add(child) {
                            let _ = tell.send(end);
                        }
                        continue;
                    }
                    None => return,
                },
                _ = signal => {}
                () = tokio::time::sleep(look) => {}
            }
            let began = std::time::Instant::now();
            for end in reaper.round() {
                let _ = tell.send(end);
            }
            tokio::time::sleep(PAUSE.max(began.elapsed() * 4)).await;
        }
    }
}

/// A process handle can only be waited for: a thread for each.
#[cfg(windows)]
mod system {
    use std::sync::atomic::Ordering;

    use super::*;

    pub(super) fn watch(
        pane_id: PaneId,
        child: Box<dyn Child + Send + Sync>,
        reaped: Arc<AtomicBool>,
        events: mpsc::Sender<AppEvent>,
    ) -> std::io::Result<()> {
        let wait = move |mut child: Box<dyn Child + Send + Sync>| {
            let exit_reason = reason_of(pane_id, child.wait());
            reaped.store(true, Ordering::Release);
            let died = AppEvent::PaneDied {
                pane_id,
                exit_reason,
            };
            if let Err(err) = events.blocking_send(died) {
                not_told(pane_id, &err);
            }
        };
        crate::thread_spawn::spawn_named_with("herdr-pane-wait", child, wait).map_err(
            |(mut child, err)| {
                let _ = child.kill();
                err
            },
        )
    }
}
