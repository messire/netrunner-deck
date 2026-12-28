//! A mutex that can say how long it was held (`DECK_SYNC_STATS`, for the
//! bench of docs/adr/0017-node-sync.md). Unmeasured it is only the mutex.

use std::ops::{Deref, DerefMut};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};
use std::sync::{Condvar, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use serde_json::{json, Value};

static MEASURED: AtomicBool = AtomicBool::new(false);

/// From now on every hold is measured.
pub fn measure() {
    MEASURED.store(true, Relaxed);
}

#[derive(Default)]
pub struct Timed<T> {
    inner: Mutex<T>,
    count: AtomicU64,
    total_us: AtomicU64,
    max_us: AtomicU64,
}

pub struct Held<'a, T> {
    // `None` only while it waits.
    guard: Option<MutexGuard<'a, T>>,
    since: Option<Instant>,
    lock: &'a Timed<T>,
}

impl<T> Timed<T> {
    pub fn new(inner: T) -> Timed<T> {
        Timed {
            inner: Mutex::new(inner),
            count: AtomicU64::new(0),
            total_us: AtomicU64::new(0),
            max_us: AtomicU64::new(0),
        }
    }

    pub fn lock(&self) -> Held<'_, T> {
        let guard = self.inner.lock().unwrap_or_else(PoisonError::into_inner);
        Held {
            guard: Some(guard),
            since: MEASURED.load(Relaxed).then(Instant::now),
            lock: self,
        }
    }

    /// Since the server began: how often it was held, the longest and all.
    pub fn stats(&self) -> Value {
        json!({
            "count": self.count.load(Relaxed),
            "max_us": self.max_us.load(Relaxed),
            "total_us": self.total_us.load(Relaxed),
        })
    }
}

impl<T> Held<'_, T> {
    fn note(&mut self) {
        if let Some(since) = self.since.take() {
            let us = since.elapsed().as_micros() as u64;
            self.lock.count.fetch_add(1, Relaxed);
            self.lock.total_us.fetch_add(us, Relaxed);
            self.lock.max_us.fetch_max(us, Relaxed);
        }
    }

    /// Waits on `changed` with the lock let go.
    pub fn wait(mut self, changed: &Condvar, timeout: Duration) -> Self {
        self.note();
        if let Some(guard) = self.guard.take() {
            let (guard, _) = changed
                .wait_timeout(guard, timeout)
                .unwrap_or_else(PoisonError::into_inner);
            self.guard = Some(guard);
        }
        self.since = MEASURED.load(Relaxed).then(Instant::now);
        self
    }
}

impl<T> Drop for Held<'_, T> {
    fn drop(&mut self) {
        self.note();
    }
}

impl<T> Deref for Held<'_, T> {
    type Target = T;
    fn deref(&self) -> &T {
        self.guard.as_ref().expect("held")
    }
}

impl<T> DerefMut for Held<'_, T> {
    fn deref_mut(&mut self) -> &mut T {
        self.guard.as_mut().expect("held")
    }
}
