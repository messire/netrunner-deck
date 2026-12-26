//! `deck-server work heavy`: builds, whole test sets and the like take turns
//! on a machine, however many sessions there are (ADR 0016, "The queue").
//!
//! A slot is a file locked by the process that waits with the command. The
//! system frees the lock when that process ends, however it ends: nothing
//! has to be cleaned up after a crash, and no server has to run.

use std::fs::{File, OpenOptions, TryLockError};
use std::path::Path;
use std::time::{Duration, Instant};

/// Set for the command: what it runs under `work heavy` itself needs no
/// second slot, for which it might wait for ever.
pub const INSIDE_ENV: &str = "DECK_HEAVY";
/// How often one that waits says so. Below the shortest `stall_s`, and with
/// more than the bytes a minute `load::Tree::worked` takes for work.
pub const SAY_EVERY: Duration = Duration::from_secs(50);
const LOOK_EVERY: Duration = Duration::from_millis(500);

/// About one a four cores, or what the user set in `constructs.json`.
pub fn slots(set: Option<u32>) -> u32 {
    let cores = std::thread::available_parallelism().map_or(1, |n| n.get());
    set.unwrap_or(u32::try_from(cores / 4).unwrap_or(1))
        .clamp(1, 256)
}

/// Takes one of `n` slots in `dir`; `None`: all are taken. Held as long as
/// the file is open.
pub fn take(dir: &Path, n: u32) -> std::io::Result<Option<File>> {
    std::fs::create_dir_all(dir)?;
    for i in 1..=n {
        let file = OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true)
            .open(dir.join(format!("slot-{i}")))?;
        match file.try_lock() {
            Ok(()) => return Ok(Some(file)),
            Err(TryLockError::WouldBlock) => {}
            Err(TryLockError::Error(e)) => return Err(e),
        }
    }
    Ok(None)
}

/// Waits for a slot. `slots` is asked anew each time, as the user may change
/// it meanwhile. `say` gets a line at once and then every [`SAY_EVERY`].
pub fn wait(
    dir: &Path,
    what: &str,
    slots: impl Fn() -> u32,
    mut say: impl FnMut(&str),
) -> std::io::Result<File> {
    let began = Instant::now();
    let mut said: Option<Instant> = None;
    loop {
        let n = slots();
        if let Some(slot) = take(dir, n)? {
            if said.is_some() {
                say(&format!(
                    "deck-server work heavy: a slot is free after {} s, {what} starts",
                    began.elapsed().as_secs()
                ));
            }
            return Ok(slot);
        }
        if said.is_none_or(|at| at.elapsed() >= SAY_EVERY) {
            said = Some(Instant::now());
            let line = waits(what, n, began.elapsed().as_secs());
            // There only what reaches the disk counts as written.
            if cfg!(target_os = "macos") {
                let _ = File::create(dir.join("waiting")).and_then(|mut f| {
                    std::io::Write::write_all(&mut f, line.as_bytes())?;
                    f.sync_all()
                });
            }
            say(&line);
        }
        std::thread::sleep(LOOK_EVERY);
    }
}

fn waits(what: &str, n: u32, s: u64) -> String {
    format!(
        "deck-server work heavy: {what} has waited {s} s for a slot: {} on this machine at work (this is a wait, nothing hangs)",
        if n == 1 { "the only heavy operation allowed is".into() } else { format!("all {n} heavy operations allowed are") }
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_slot_is_one_holders_and_comes_free_by_itself() {
        let dir = std::env::temp_dir().join(format!("deck-heavy-{}", crate::runs::random()));
        let a = take(&dir, 2).unwrap().unwrap();
        let b = take(&dir, 2).unwrap().unwrap();
        assert!(take(&dir, 2).unwrap().is_none());
        // More of them, set while others wait.
        assert!(take(&dir, 3).unwrap().is_some());
        drop(a);
        let a = take(&dir, 2).unwrap().unwrap();
        // One waits, says so, and goes on when a slot is free.
        let (tell, told) = std::sync::mpsc::channel();
        let at = dir.clone();
        let third = std::thread::spawn(move || {
            wait(
                &at,
                "the build",
                || 2,
                |l| tell.send(l.to_string()).unwrap(),
            )
            .map(drop)
        });
        let first = told.recv_timeout(Duration::from_secs(10)).unwrap();
        assert!(first.contains("the build has waited 0 s"), "{first}");
        drop(b);
        third.join().unwrap().unwrap();
        assert!(told.recv().unwrap().contains("starts"));
        drop(a);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn who_waits_is_not_taken_for_one_that_hangs() {
        use crate::load::{Process, Tree};
        let tree = |wrote| {
            Tree(vec![Process {
                pid: 9,
                wrote,
                ..Default::default()
            }])
        };
        let line = waits("x", 1, 0).len() as u64 + 1;
        assert!(tree(line).worked(&tree(0), 60_000), "{line} bytes a minute");
        assert!(
            SAY_EVERY < Duration::from_secs(60),
            "stall_s is 60 at least"
        );
    }

    #[test]
    fn slots_go_by_the_machine_and_the_users_word() {
        assert!(slots(None) >= 1);
        assert_eq!((slots(Some(5)), slots(Some(0))), (5, 1));
    }
}
