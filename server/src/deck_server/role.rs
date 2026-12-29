//! `deck-server role ...`, in an agent's shell: the roles of the catalogue (ADR 0018).

/// Returns the exit code.
pub(crate) fn run(_args: &[String]) -> i32 {
    eprintln!("deck-server role is off on this server");
    1
}
