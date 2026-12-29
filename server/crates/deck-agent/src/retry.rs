//! A write that failed is tried again, with growing pauses, until it is done.

use std::time::Duration;

const PAUSE: Duration = Duration::from_secs(5);
const LONGEST: Duration = Duration::from_secs(60);

#[derive(Debug, Default)]
pub struct Retry {
    /// Failures in a row.
    failed: u32,
}

impl Retry {
    /// How a try went. `Some`: after how long the next one is due, and whether
    /// this failure is the first in a row, which is the one to log.
    pub fn tried(&mut self, ok: bool) -> Option<(Duration, bool)> {
        if ok {
            self.failed = 0;
            return None;
        }
        self.failed = self.failed.saturating_add(1);
        let pause = PAUSE * (1 << (self.failed - 1).min(10));
        Some((pause.min(LONGEST), self.failed == 1))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_failure_is_tried_again_with_growing_pauses_and_logged_once() {
        let mut retry = Retry::default();
        assert_eq!(retry.tried(true), None);
        let tries: Vec<(u64, bool)> = (0..40)
            .map(|_| retry.tried(false).unwrap())
            .map(|(pause, log)| (pause.as_secs(), log))
            .collect();
        assert_eq!(
            tries[..5],
            [
                (5, true),
                (10, false),
                (20, false),
                (40, false),
                (60, false)
            ]
        );
        assert_eq!(tries[39], (60, false));
        // It worked: the next trouble is a new one.
        assert_eq!(retry.tried(true), None);
        assert_eq!(retry.tried(false), Some((PAUSE, true)));
    }
}
