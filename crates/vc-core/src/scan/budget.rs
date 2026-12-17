//! A counting budget (semaphore) that bounds what is in flight between pipeline stages by size rather than by item:
//! bytes of loaded audio between the reader and the decode pool, windows of features between the decode pool and the
//! inference thread. A request larger than the whole budget is clamped to it, so a very large item runs alone.

use std::sync::{Arc, Condvar, Mutex, MutexGuard};

#[derive(Debug)]
pub(crate) struct Budget {
    cap: u64,
    used: Mutex<u64>,
    freed: Condvar,
}

impl Budget {
    pub fn new(cap: u64) -> Arc<Self> {
        Arc::new(Self {
            cap: cap.max(1),
            used: Mutex::new(0),
            freed: Condvar::new(),
        })
    }

    fn lock(&self) -> MutexGuard<'_, u64> {
        self.used.lock().unwrap_or_else(|p| p.into_inner())
    }

    /// Blocks until `amount` (clamped to the cap) fits, then holds it until the permit drops.
    pub fn acquire(self: &Arc<Self>, amount: u64) -> Permit {
        let amount = amount.clamp(1, self.cap);
        let mut used = self.lock();
        while *used + amount > self.cap {
            used = self.freed.wait(used).unwrap_or_else(|p| p.into_inner());
        }
        *used += amount;
        Permit {
            budget: Arc::clone(self),
            amount,
        }
    }

    #[cfg(test)]
    pub fn in_use(&self) -> u64 {
        *self.lock()
    }
}

/// Holds part of a [`Budget`]; releases it on drop.
#[derive(Debug)]
pub(crate) struct Permit {
    budget: Arc<Budget>,
    amount: u64,
}

impl Drop for Permit {
    fn drop(&mut self) {
        let mut used = self.budget.lock();
        *used = used.saturating_sub(self.amount);
        drop(used);
        self.budget.freed.notify_all();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn oversized_requests_are_clamped_and_permits_release() {
        let b = Budget::new(10);
        let big = b.acquire(1_000);
        assert_eq!(b.in_use(), 10);
        let b2 = Arc::clone(&b);
        let waiter = std::thread::spawn(move || {
            let _p = b2.acquire(3);
        });
        std::thread::sleep(Duration::from_millis(50));
        assert!(!waiter.is_finished(), "must wait while the budget is full");
        drop(big);
        waiter.join().unwrap();
        assert_eq!(b.in_use(), 0);
    }
}
