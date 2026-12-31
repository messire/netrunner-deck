//! How much all clients together may read (ADR 0020, "On the way to Deck").

use crate::wire::Wait;

/// Bytes at once, after a while without any.
const BURST: u64 = 48 * 1024;
/// Bytes a second, and while it is measured in detail.
const RATE: u64 = 1024;
const RATE_DETAIL: u64 = 5 * 1024;

/// One for the whole server. Ask for the most a reply may have before it is
/// made, and give back what it did not need.
#[derive(Debug)]
pub struct Limiter {
    /// Thousandths of a byte.
    left: u64,
    at: u64,
}

impl Limiter {
    /// `now` is monotonic, ms.
    pub fn new(now: u64) -> Limiter {
        Limiter {
            left: BURST * 1000,
            at: now,
        }
    }

    /// Takes the bytes, or says how long to wait for them.
    pub fn take(&mut self, bytes: usize, now: u64, detail: bool) -> Result<(), Wait> {
        let rate = if detail { RATE_DETAIL } else { RATE };
        let more = now.saturating_sub(self.at).saturating_mul(rate);
        self.at = self.at.max(now);
        self.left = self.left.saturating_add(more).min(BURST * 1000);
        // (More than a burst would never come.)
        let bytes = (bytes as u64).min(BURST) * 1000;
        if bytes <= self.left {
            self.left -= bytes;
            return Ok(());
        }
        Err(Wait {
            wait_ms: (bytes - self.left).div_ceil(rate),
        })
    }

    pub fn give_back(&mut self, bytes: usize) {
        let more = (bytes as u64).saturating_mul(1000);
        self.left = self.left.saturating_add(more).min(BURST * 1000);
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
            assert!(sent <= 48 * 1024 + 600 * rate, "{sent}");
            assert!(sent >= 600 * rate * 9 / 10, "{sent}");
        }
    }

    #[test]
    fn the_wait_is_as_long_as_it_says() {
        let mut l = Limiter::new(5);
        assert_eq!(l.take(48 * 1024, 5, false), Ok(()));
        let wait = l.take(1024, 5, false).unwrap_err().wait_ms;
        assert_eq!(wait, 1000);
        assert!(l.take(1024, 5 + wait - 1, false).is_err());
        assert_eq!(l.take(1024, 5 + wait, false), Ok(()));
        // More than there ever is waits for all there is.
        let wait = l.take(usize::MAX, 5 + wait, false).unwrap_err().wait_ms;
        assert_eq!(wait, 48_000);
    }
}
