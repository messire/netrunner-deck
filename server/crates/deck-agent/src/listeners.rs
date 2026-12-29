//! The clients of `deck.agent.subscribe` (an older Deck, a plugin). Each gets
//! every event of a chat in its order, so nothing can be left out for one that
//! reads slowly; and nobody waits for it. One that is too far behind is given up:
//! it gets what waits for it, then its stream ends, and it subscribes again from
//! the last event it saw. What it missed is in the chat's [`crate::Backlog`].

use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::sync::Arc;
use std::time::Duration;

/// What may wait for one of them. (A single longer line may, too.)
pub const MOST_WAITING: usize = 1024 * 1024;

/// All that waits, for the server's numbers.
static WAITING: AtomicUsize = AtomicUsize::new(0);

pub fn waiting() -> usize {
    WAITING.load(Relaxed)
}

/// The end that tells.
#[derive(Debug)]
pub struct Listener {
    tx: mpsc::Sender<Arc<str>>,
    waiting: Arc<AtomicUsize>,
}

/// The end that is written to the client.
#[derive(Debug)]
pub struct Lines {
    rx: mpsc::Receiver<Arc<str>>,
    waiting: Arc<AtomicUsize>,
}

pub fn listener() -> (Listener, Lines) {
    let (tx, rx) = mpsc::channel();
    let waiting = Arc::new(AtomicUsize::new(0));
    let tell = Listener {
        tx,
        waiting: Arc::clone(&waiting),
    };
    (tell, Lines { rx, waiting })
}

impl Listener {
    /// Never waits. `false`: it is gone, or too far behind, and is told nothing
    /// more; this end is to be dropped.
    pub fn tell(&self, line: &Arc<str>) -> bool {
        let behind = self.waiting.load(Relaxed);
        if behind > 0 && behind + line.len() > MOST_WAITING {
            return false;
        }
        self.waiting.fetch_add(line.len(), Relaxed);
        WAITING.fetch_add(line.len(), Relaxed);
        let told = self.tx.send(Arc::clone(line)).is_ok();
        if !told {
            WAITING.fetch_sub(line.len(), Relaxed);
        }
        told
    }
}

impl Lines {
    /// `Disconnected`: there will be no more.
    pub fn next(&self, timeout: Duration) -> Result<Arc<str>, RecvTimeoutError> {
        let line = self.rx.recv_timeout(timeout)?;
        self.waiting.fetch_sub(line.len(), Relaxed);
        WAITING.fetch_sub(line.len(), Relaxed);
        Ok(line)
    }
}

/// (Its other end is dropped before.)
impl Drop for Lines {
    fn drop(&mut self) {
        let left: usize = self.rx.try_iter().map(|line| line.len()).sum();
        WAITING.fetch_sub(left, Relaxed);
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::Backlog;

    const NOW: Duration = Duration::ZERO;

    #[test]
    fn one_that_reads_slowly_is_ended_and_misses_nothing() {
        let (slow, lines) = listener();
        let (fast, others) = listener();
        let (mut slow, mut kept) = (Some(slow), Backlog::default());
        let (mut to_fast, mut most) = (Vec::new(), 0);
        let text = "x".repeat(64 * 1024);
        for seq in 1..=100 {
            let msg = json!({ "type": "assistant", "text": text });
            kept.push(seq, &msg);
            let line: Arc<str> = crate::event_line(seq, &msg).into();
            assert!(fast.tell(&line), "it waits for nobody");
            to_fast.push(
                crate::parse_event_line(&others.next(NOW).unwrap())
                    .unwrap()
                    .0,
            );
            slow = slow.filter(|s| s.tell(&line));
            most = most.max(lines.waiting.load(Relaxed));
        }
        assert_eq!(to_fast, (1..=100).collect::<Vec<u64>>());
        assert!(slow.is_none());
        assert!(most > MOST_WAITING / 2 && most <= MOST_WAITING, "{most}");
        // What waited is still written, then the stream ends.
        let mut seen = Vec::new();
        let end = loop {
            match lines.next(NOW) {
                Ok(line) => seen.push(crate::parse_event_line(&line).unwrap().0),
                Err(end) => break end,
            }
        };
        assert_eq!(end, RecvTimeoutError::Disconnected);
        assert_eq!(lines.waiting.load(Relaxed), 0);
        // It comes again with the last one it saw (`after_seq`).
        let rest = kept.since(seen.last().copied());
        seen.extend(rest.iter().map(|e| e.seq));
        assert_eq!(seen, to_fast);
    }

    #[test]
    fn a_line_longer_than_the_limit_comes_to_one_that_keeps_up() {
        let (tell, lines) = listener();
        let long: Arc<str> = "x".repeat(MOST_WAITING + 1).into();
        assert!(tell.tell(&long));
        assert!(!tell.tell(&"next".into()));
        assert_eq!(lines.next(NOW), Ok(long.clone()));
        assert!(tell.tell(&long));
        drop(lines);
        assert!(!tell.tell(&"nobody is there".into()));
    }
}
