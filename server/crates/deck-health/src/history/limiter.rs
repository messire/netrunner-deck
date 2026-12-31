//! How much all clients together may read (ADR 0020, "On the way to Deck").

use crate::wire::Wait;

/// Bytes at once, after a while without any.
const BURST: u64 = 48 * 1024;
/// Bytes a second, and while it is measured in detail.
const RATE: u64 = 1024;
const RATE_DETAIL: u64 = 5 * 1024;

/// One for the whole server. Take the most a reply may have before it is made,
/// and give back what it did not need.
///
/// Who asks gets a page while anything is left, whatever its size, and all wait
/// until that is made up for. If a page had to fit, those who ask for small ones
/// would keep the rest from ever getting one.
#[derive(Debug)]
pub struct Limiter {
    /// Thousandths of a byte; below 0: more than there was is on its way.
    left: i64,
    at: u64,
}

const FULL: i64 = BURST as i64 * 1000;

fn thousandths(bytes: u64) -> i64 {
    bytes.min(BURST) as i64 * 1000
}

impl Limiter {
    /// `now` is monotonic, ms.
    pub fn new(now: u64) -> Limiter {
        Limiter {
            left: FULL,
            at: now,
        }
    }

    /// Takes the bytes, or says how long to wait.
    pub fn take(&mut self, bytes: usize, now: u64, detail: bool) -> Result<(), Wait> {
        let rate = if detail { RATE_DETAIL } else { RATE };
        // (No longer than it takes to fill it from the deepest it can be.)
        let since = now.saturating_sub(self.at).min(1000 * 1000);
        self.at = self.at.max(now);
        self.left = (self.left + (since * rate) as i64).min(FULL);
        if self.left > 0 {
            self.left -= thousandths(bytes as u64);
            return Ok(());
        }
        Err(Wait {
            wait_ms: (self.left.unsigned_abs() + 1).div_ceil(rate),
        })
    }

    pub fn give_back(&mut self, bytes: usize) {
        self.left = (self.left + thousandths(bytes as u64)).min(FULL);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_readers_together_stay_within_the_rate() {
        for (detail, rate) in [(false, 1024), (true, 5 * 1024)] {
            let mut l = Limiter::new(0);
            let mut sent = 0;
            // Three who ask all the time, for ten minutes.
            for now in (0..600_000).step_by(100) {
                for _ in 0..3 {
                    if l.take(16 * 1024, now, detail).is_ok() {
                        // The replies turned out smaller.
                        l.give_back(6 * 1024);
                        sent += 10 * 1024;
                    }
                }
            }
            // (And the last page, which was not there yet.)
            assert!(sent <= (48 + 10) * 1024 + 600 * rate, "{sent}");
            assert!(sent >= 600 * rate * 9 / 10, "{sent}");
        }
    }

    #[test]
    fn a_large_page_comes_beside_many_small_ones() {
        let mut l = Limiter::new(0);
        let mut large = 0;
        for now in (0..600_000).step_by(1000) {
            // Five open screens, and one that opens.
            for _ in 0..5 {
                if l.take(6 * 1024, now, false).is_ok() {
                    l.give_back(3 * 1024);
                }
            }
            large += u32::from(l.take(16 * 1024, now, false).is_ok());
        }
        assert!(large > 0);
    }

    #[test]
    fn the_wait_is_as_long_as_it_says() {
        let mut l = Limiter::new(5);
        assert_eq!(l.take(48 * 1024, 5, false), Ok(()));
        assert_eq!(l.take(1024, 6, false), Ok(()));
        let wait = l.take(1024, 6, false).unwrap_err().wait_ms;
        assert_eq!(wait, 1000);
        assert!(l.take(1024, 6 + wait - 1, false).is_err());
        assert_eq!(l.take(1024, 6 + wait, false), Ok(()));
        // No page is more than all there ever is.
        let _ = l.take(usize::MAX, 9000, false);
        assert!(l.take(1, 9000, false).unwrap_err().wait_ms <= 48_000);
    }
}
