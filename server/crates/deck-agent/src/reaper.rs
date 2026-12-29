//! The ends of child processes, seen without a thread that waits for each.
//! Whoever has a [`Reaper`] asks it for a [`Reaper::round`] when a child may
//! have ended (`SIGCHLD`). Each child is asked by itself: one that somebody
//! else waits for is never taken.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

/// A child process that is waited for.
pub struct Child<E> {
    /// Its end once it has one (it is reaped then), or that it cannot be
    /// waited for.
    pub ended: Box<dyn FnMut() -> Option<E> + Send>,
    /// Set as soon as it is reaped: its PID may be another's from then on.
    pub reaped: Arc<AtomicBool>,
}

impl<E> Child<E> {
    fn ask(&mut self) -> Option<E> {
        let end = (self.ended)()?;
        self.reaped.store(true, Ordering::Release);
        Some(end)
    }
}

pub struct Reaper<E> {
    children: Vec<Child<E>>,
}

impl<E> Default for Reaper<E> {
    fn default() -> Reaper<E> {
        Reaper {
            children: Vec::new(),
        }
    }
}

impl<E> Reaper<E> {
    /// A new child; its end if it has ended already (its signal came before).
    pub fn add(&mut self, mut child: Child<E>) -> Option<E> {
        let end = child.ask();
        if end.is_none() {
            self.children.push(child);
        }
        end
    }

    /// The ends since the last round. All children are asked before anybody
    /// is told.
    pub fn round(&mut self) -> Vec<E> {
        let mut ends = Vec::new();
        self.children.retain_mut(|child| match child.ask() {
            Some(end) => {
                ends.push(end);
                false
            }
            None => true,
        });
        ends
    }

    pub fn len(&self) -> usize {
        self.children.len()
    }

    pub fn is_empty(&self) -> bool {
        self.children.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use std::process::{Child as Process, Command, Stdio};
    use std::time::{Duration, Instant};

    use super::*;

    fn child(mut process: Process, name: u32) -> (Child<(u32, bool)>, Arc<AtomicBool>) {
        let reaped = Arc::new(AtomicBool::new(false));
        let child = Child {
            ended: Box::new(move || match process.try_wait() {
                Ok(status) => status.map(|s| (name, s.success())),
                Err(_) => Some((name, false)),
            }),
            reaped: Arc::clone(&reaped),
        };
        (child, reaped)
    }

    /// Lives until its stdin is closed.
    fn waits() -> Process {
        let mut command = if cfg!(windows) {
            Command::new("findstr")
        } else {
            Command::new("cat")
        };
        if cfg!(windows) {
            command.arg("x");
        }
        command
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .spawn()
            .unwrap()
    }

    fn rounds(reaper: &mut Reaper<(u32, bool)>, want: usize) -> Vec<(u32, bool)> {
        let (begun, mut ends) = (Instant::now(), Vec::new());
        while ends.len() < want && begun.elapsed() < Duration::from_secs(10) {
            ends.extend(reaper.round());
            std::thread::sleep(Duration::from_millis(10));
        }
        ends
    }

    #[test]
    fn each_end_is_seen_once_and_the_others_go_on() {
        let mut reaper = Reaper::default();
        let (mut a, b) = (waits(), waits());
        let (stdin_a, mut b) = (a.stdin.take(), b);
        let stdin_b = b.stdin.take();
        let ((a, a_reaped), (b, b_reaped)) = (child(a, 1), child(b, 2));
        assert!(reaper.add(a).is_none() && reaper.add(b).is_none());
        assert!(reaper.round().is_empty());
        drop(stdin_a);
        assert_eq!(rounds(&mut reaper, 1).len(), 1);
        assert!(a_reaped.load(Ordering::Acquire) && !b_reaped.load(Ordering::Acquire));
        assert_eq!(reaper.len(), 1);
        drop(stdin_b);
        assert_eq!(rounds(&mut reaper, 1)[0].0, 2);
        assert!(b_reaped.load(Ordering::Acquire) && reaper.is_empty());
        assert!(reaper.round().is_empty());
    }

    #[test]
    fn one_that_ended_before_it_was_known_is_seen_at_once() {
        let mut process = waits();
        drop(process.stdin.take());
        // (Not `wait`: that would reap it.)
        std::thread::sleep(Duration::from_millis(500));
        let mut reaper = Reaper::default();
        let (known, reaped) = child(process, 3);
        assert_eq!(reaper.add(known).map(|e| e.0), Some(3));
        assert!(reaped.load(Ordering::Acquire) && reaper.is_empty());
    }

    #[test]
    fn all_flags_are_set_before_anybody_is_told() {
        let mut reaper = Reaper::default();
        let mut flags = Vec::new();
        for n in 0..50 {
            let reaped = Arc::new(AtomicBool::new(false));
            flags.push(Arc::clone(&reaped));
            let mut asked = 0;
            let ended = Box::new(move || {
                asked += 1;
                (asked == 2).then_some(n)
            });
            assert_eq!(reaper.add(Child { ended, reaped }), None);
        }
        let ends = reaper.round();
        assert_eq!(ends, (0..50).collect::<Vec<_>>());
        assert!(flags.iter().all(|f| f.load(Ordering::Acquire)));
    }
}
