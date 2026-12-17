//! Scan progress counters shared by the pipeline threads, emitted to the listener at most every
//! [`super::ScanConfig::progress_interval`] (default 100 ms, i.e. at most 10 events per second).

use std::sync::{Mutex, MutexGuard};
use std::time::{Duration, Instant};

use crate::store::RootId;

/// What a scan is doing.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ScanPhase {
    /// Waiting for its turn or checking the root.
    Starting,
    /// Listing folders (no audio is read yet).
    Walking,
    /// Reading, decoding and embedding.
    Scanning,
    /// Waiting for the last tracks to be embedded and committed.
    Finishing,
    /// Removing what the scan did not see.
    Pruning,
    /// Over (see the [`super::ScanReport`]).
    Done,
}

/// Progress of one scan. Counters only grow; `files_found` grows as zips are opened.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScanProgress {
    /// The root being scanned.
    pub root_id: RootId,
    /// Current phase.
    pub phase: ScanPhase,
    /// Audio files found: on disk, plus entries of every zip opened so far. Junk is never counted.
    pub files_found: u64,
    /// Audio files dealt with (recorded, skipped as unchanged, or failed).
    pub files_done: u64,
    /// Files skipped because their `(size, mtime)` and group were unchanged.
    pub skipped: u64,
    /// New or changed locations whose content was already embedded (found elsewhere): not embedded again.
    pub duplicates: u64,
    /// Audio decoded and embedded in this scan.
    pub embedded: u64,
    /// Windows embedded in this scan.
    pub windows: u64,
    /// Embedded audio whose sample rate could only be converted approximately (ratio terms over the resampler's cap;
    /// see `audio::ResamplePath::Approximate`).
    pub approximate_resample: u64,
    /// Errors recorded (see the store's scan errors of the root).
    pub errors: u64,
    /// On-disk zips found by the walk.
    pub zips_found: u64,
    /// On-disk zips dealt with (opened, skipped or failed).
    pub zips_done: u64,
    /// On-disk zips skipped without opening them (unchanged `(size, mtime)`, nothing missing inside).
    pub zips_skipped: u64,
    /// On-disk zips opened (read the central directory).
    pub zips_opened: u64,
    /// The file or entry most recently started (root-relative; `zip > entry` inside zips).
    pub current: Option<String>,
    /// The inference device, once known.
    pub device: Option<String>,
}

impl ScanProgress {
    pub(crate) fn new(root_id: RootId) -> Self {
        Self {
            root_id,
            phase: ScanPhase::Starting,
            files_found: 0,
            files_done: 0,
            skipped: 0,
            duplicates: 0,
            embedded: 0,
            windows: 0,
            approximate_resample: 0,
            errors: 0,
            zips_found: 0,
            zips_done: 0,
            zips_skipped: 0,
            zips_opened: 0,
            current: None,
            device: None,
        }
    }
}

/// Shared counters plus the throttle.
pub(crate) struct Tracker<'a> {
    state: Mutex<ScanProgress>,
    last_emit: Mutex<Option<Instant>>,
    interval: Duration,
    listener: &'a (dyn Fn(&ScanProgress) + Sync),
}

impl<'a> Tracker<'a> {
    pub fn new(
        root_id: RootId,
        interval: Duration,
        listener: &'a (dyn Fn(&ScanProgress) + Sync),
    ) -> Self {
        Self {
            state: Mutex::new(ScanProgress::new(root_id)),
            last_emit: Mutex::new(None),
            interval,
            listener,
        }
    }

    fn lock(&self) -> MutexGuard<'_, ScanProgress> {
        self.state.lock().unwrap_or_else(|p| p.into_inner())
    }

    /// Changes the counters, then emits if the interval has passed.
    pub fn update(&self, f: impl FnOnce(&mut ScanProgress)) {
        f(&mut self.lock());
        self.emit(false);
    }

    /// Emits now (phase changes, the end).
    pub fn flush(&self) {
        self.emit(true);
    }

    pub fn snapshot(&self) -> ScanProgress {
        self.lock().clone()
    }

    fn emit(&self, force: bool) {
        let mut last = self.last_emit.lock().unwrap_or_else(|p| p.into_inner());
        let now = Instant::now();
        if !force && last.is_some_and(|t| now.duration_since(t) < self.interval) {
            return;
        }
        *last = Some(now);
        // Taken under `last_emit`, so listeners see snapshots in order.
        let snapshot = self.snapshot();
        (self.listener)(&snapshot);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    #[test]
    fn updates_are_throttled_but_flushes_always_emit() {
        let count = AtomicUsize::new(0);
        let listener = |_: &ScanProgress| {
            count.fetch_add(1, Ordering::SeqCst);
        };
        let t = Tracker::new(RootId(1), Duration::from_secs(3600), &listener);
        for _ in 0..100 {
            t.update(|p| p.files_done += 1);
        }
        assert_eq!(count.load(Ordering::SeqCst), 1);
        t.flush();
        assert_eq!(count.load(Ordering::SeqCst), 2);
        assert_eq!(t.snapshot().files_done, 100);
    }
}
