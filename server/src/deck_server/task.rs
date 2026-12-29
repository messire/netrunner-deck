//! `deck-server task ...`, in an agent's shell: tasks that outlive a session (ADR 0018).

/// Returns the exit code.
pub(crate) fn run(_args: &[String]) -> i32 {
    eprintln!("deck-server task is off on this server");
    1
}
