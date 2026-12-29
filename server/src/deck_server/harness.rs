//! `deck-server harness ...`, in an agent's shell: what skills, tools and learned items there are (ADR 0018).

/// Returns the exit code.
pub(crate) fn run(_args: &[String]) -> i32 {
    eprintln!("deck-server harness is off on this server");
    1
}
