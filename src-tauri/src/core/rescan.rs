//! When a reconnected drive gets its automatic re-scan: a root must stay online for a short settle time, and a root
//! that was just queued is not queued again for a cooldown, so a flapping drive costs one scan, not one per flap.

use std::collections::HashMap;
use std::time::{Duration, Instant};

use vc_core::store::RootId;

/// How long a root must stay online after `RootOnline` before its re-scan is queued.
pub(crate) const RESCAN_SETTLE: Duration = Duration::from_secs(5);
/// How long after an automatic re-scan was queued for a root another one is not queued for it.
pub(crate) const RESCAN_COOLDOWN: Duration = Duration::from_secs(120);

/// Debounce state of the automatic re-scans (see the module docs).
#[derive(Debug)]
pub(crate) struct RescanGate {
    pub(crate) settle: Duration,
    cooldown: Duration,
    next_token: u64,
    /// The newest `RootOnline` of each root still waiting out its settle time.
    waiting: HashMap<RootId, u64>,
    last_queued: HashMap<RootId, Instant>,
}

impl Default for RescanGate {
    fn default() -> Self {
        Self::new(RESCAN_SETTLE, RESCAN_COOLDOWN)
    }
}

impl RescanGate {
    pub(crate) fn new(settle: Duration, cooldown: Duration) -> Self {
        Self {
            settle,
            cooldown,
            next_token: 0,
            waiting: HashMap::new(),
            last_queued: HashMap::new(),
        }
    }

    /// The root came online: starts (or restarts) its settle wait. The returned token goes to [`RescanGate::due`].
    pub(crate) fn online(&mut self, root: RootId) -> u64 {
        self.next_token += 1;
        self.waiting.insert(root, self.next_token);
        self.next_token
    }

    /// The root went offline (or is gone): a pending settle wait is void.
    pub(crate) fn offline(&mut self, root: RootId) {
        self.waiting.remove(&root);
    }

    /// Whether the settle wait `token` ended with a re-scan due: it is the newest wait of the root (no flap since)
    /// and none was queued within the cooldown.
    pub(crate) fn due(&mut self, root: RootId, token: u64, now: Instant) -> bool {
        if self.waiting.get(&root) != Some(&token) {
            return false;
        }
        self.waiting.remove(&root);
        !self
            .last_queued
            .get(&root)
            .is_some_and(|at| now.saturating_duration_since(*at) < self.cooldown)
    }

    /// An automatic re-scan of `root` was queued (at startup or after a reconnect).
    pub(crate) fn queued(&mut self, root: RootId, now: Instant) {
        self.last_queued.insert(root, now);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ROOT: RootId = RootId(1);

    #[test]
    fn only_the_newest_online_of_a_flap_is_due() {
        let mut gate = RescanGate::new(Duration::ZERO, Duration::from_secs(60));
        let now = Instant::now();
        let first = gate.online(ROOT);
        let second = gate.online(ROOT);
        assert!(!gate.due(ROOT, first, now));
        assert!(gate.due(ROOT, second, now));
        // The wait was consumed.
        assert!(!gate.due(ROOT, second, now));
    }

    #[test]
    fn going_offline_voids_the_wait() {
        let mut gate = RescanGate::new(Duration::ZERO, Duration::from_secs(60));
        let token = gate.online(ROOT);
        gate.offline(ROOT);
        assert!(!gate.due(ROOT, token, Instant::now()));
    }

    #[test]
    fn a_recently_queued_root_waits_out_the_cooldown() {
        let mut gate = RescanGate::new(Duration::ZERO, Duration::from_secs(60));
        let start = Instant::now();
        gate.queued(ROOT, start);
        let token = gate.online(ROOT);
        assert!(!gate.due(ROOT, token, start + Duration::from_secs(59)));
        let token = gate.online(ROOT);
        assert!(gate.due(ROOT, token, start + Duration::from_secs(60)));
        // Other roots are independent.
        let other = gate.online(RootId(2));
        assert!(gate.due(RootId(2), other, start));
    }
}
