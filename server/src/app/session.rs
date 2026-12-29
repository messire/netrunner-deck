use std::time::{Duration, Instant};

use super::{App, SESSION_SAVE_DEBOUNCE};

/// Where a session could not be written, and why.
pub(crate) type SessionSaved = Result<(), (std::path::PathBuf, String)>;

/// How often a save under way is looked at.
pub(super) const SESSION_SAVE_POLL: Duration = Duration::from_millis(250);

enum SessionSaveJob {
    Clear,
    Save {
        snapshot: crate::persist::SessionSnapshot,
        history: Option<crate::persist::SessionHistorySnapshot>,
    },
}

impl App {
    pub(super) fn schedule_session_save(&mut self) {
        if self.policy.persist_session {
            self.pane_exit_checkpoint_pending = false;
            self.session_save_deadline = Some(Instant::now() + SESSION_SAVE_DEBOUNCE);
        }
    }

    pub(crate) fn sync_session_save_schedule(&mut self) {
        self.reap_finished_session_save();
        if self.state.session_dirty {
            self.state.session_dirty = false;
            self.schedule_session_save();
        }
    }

    fn reap_finished_session_save(&mut self) {
        if self
            .session_save_thread
            .as_ref()
            .is_some_and(std::thread::JoinHandle::is_finished)
        {
            self.join_session_save();
        }
    }

    fn join_session_save(&mut self) {
        if let Some(Ok(saved)) = self.session_save_thread.take().map(|t| t.join()) {
            self.note_session_saved(saved);
        }
    }

    /// One that failed (a full disk) is tried again, unless a save is due anyway.
    fn note_session_saved(&mut self, saved: SessionSaved) -> bool {
        let Some((pause, first)) = self.session_save_retry.tried(saved.is_ok()) else {
            return true;
        };
        if let Err((path, err)) = saved.as_ref() {
            if first {
                crate::logging::session_save_failed(path, err);
            }
        }
        self.session_save_deadline
            .get_or_insert_with(|| Instant::now() + pause);
        false
    }

    fn capture_session_save_job(&self) -> SessionSaveJob {
        if self.state.workspaces.is_empty() {
            SessionSaveJob::Clear
        } else {
            let snapshot = crate::persist::capture(
                &self.state.workspaces,
                &self.state.terminals,
                &self.terminal_runtimes,
                self.state.active,
                self.state.selected,
            );
            let history = self.persist_pane_history.then(|| {
                crate::persist::capture_history(
                    &snapshot,
                    &self.state.workspaces,
                    &self.terminal_runtimes,
                )
            });
            SessionSaveJob::Save { snapshot, history }
        }
    }

    pub(crate) fn start_background_session_save(&mut self) {
        if !self.policy.persist_session {
            self.session_save_deadline = None;
            return;
        }

        self.reap_finished_session_save();
        if self.session_save_thread.is_some() {
            self.session_save_deadline = Some(Instant::now() + SESSION_SAVE_POLL);
            return;
        }

        let job = self.capture_session_save_job();
        self.pane_exit_checkpoint_pending = false;
        self.session_save_deadline = None;
        let writer = self.session_writer.clone();
        match crate::thread_spawn::spawn_named("herdr-session-save", move || {
            run_session_save_job(job, &writer)
        }) {
            Ok(thread) => self.session_save_thread = Some(thread),
            Err(err) => {
                tracing::warn!(err = %err, "failed to spawn session save thread; saving inline");
                let saved =
                    run_session_save_job(self.capture_session_save_job(), &self.session_writer);
                self.note_session_saved(saved);
            }
        }
    }

    /// `false`: it could not be written.
    pub(crate) fn save_session_now(&mut self) -> bool {
        self.join_session_save();

        self.session_save_deadline = None;
        if !self.policy.persist_session {
            return true;
        }

        let saved = run_session_save_job(self.capture_session_save_job(), &self.session_writer);
        self.pane_exit_checkpoint_pending = false;
        self.note_session_saved(saved)
    }

    pub(crate) fn checkpoint_session_before_pane_exit(&mut self) {
        if !self.policy.persist_session
            || (self.pane_exit_checkpoint_pending && !self.state.session_dirty)
        {
            return;
        }
        if self.save_session_now() {
            self.pane_exit_checkpoint_pending = true;
            self.state.session_dirty = false;
        }
    }

    pub(crate) fn finish_checkpointed_pane_exit(&mut self) {
        if self.pane_exit_checkpoint_pending {
            self.state.session_dirty = false;
            self.session_save_deadline = Some(Instant::now() + SESSION_SAVE_DEBOUNCE);
        }
    }

    pub(crate) fn save_session_on_shutdown(&mut self) {
        if self.pane_exit_checkpoint_pending && !self.state.session_dirty {
            self.session_save_deadline = None;
            return;
        }
        self.save_session_now();
    }
}

fn run_session_save_job(
    job: SessionSaveJob,
    writer: &std::sync::Mutex<crate::persist::SessionWriter>,
) -> SessionSaved {
    let mut writer = match writer.lock() {
        Ok(writer) => writer,
        Err(err) => {
            tracing::warn!(err = %err, "session writer is poisoned; refusing to modify session");
            // (Trying again would not help.)
            return Ok(());
        }
    };
    let saved = match job {
        SessionSaveJob::Clear => writer.clear(),
        SessionSaveJob::Save { snapshot, history } => writer.save(&snapshot, history.as_ref()),
    };
    saved.map_err(|err| (writer.path().to_path_buf(), err.to_string()))
}
