//! The backend-owned scan queue: one worker thread, one scan at a time, roots wait in order and are never queued
//! twice. Everything the UI needs arrives as [`ScanEvent`]s; [`ScanQueue::snapshot`] gives the same state on demand
//! (e.g. after a UI reload).

use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::thread::JoinHandle;

use super::{ScanContext, ScanProgress, ScanReport, scan_root};
use crate::store::{GcReport, RootId, Store, StoreError};
use crate::volumes::{RootState, VolumeError, root_status, suppress_error_dialogs};

/// A root whose folder vanished from an online volume. Nothing was deleted; ask the user, then call
/// [`ScanQueue::resolve_missing_root`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MissingRoot {
    /// The root.
    pub root_id: RootId,
    /// Where its folder was expected.
    pub path: PathBuf,
}

/// Why [`ScanQueue::resolve_missing_root`] refused. Nothing was deleted.
#[derive(Debug, thiserror::Error)]
pub enum ResolveMissingError {
    /// The root is queued or being scanned.
    #[error("the root is queued or being scanned")]
    Busy,
    /// The root is not awaiting a decision (wrong id, already resolved, or queued again since).
    #[error("the root is not awaiting a decision")]
    NotAwaiting,
    /// The root's folder is not missing right now: its drive is offline, or the folder is back. Rescan it instead.
    #[error("the folder is not missing: its drive is offline or the folder is back")]
    NotMissing,
    /// The library or the volume state could not be read.
    #[error(transparent)]
    Volume(#[from] VolumeError),
    /// The removal failed.
    #[error(transparent)]
    Store(#[from] StoreError),
}

/// The queue's state.
#[derive(Debug, Clone, PartialEq)]
pub struct QueueSnapshot {
    /// The root being scanned.
    pub running: Option<RootId>,
    /// Roots waiting, in order.
    pub pending: Vec<RootId>,
    /// Roots awaiting the user's decision (see [`MissingRoot`]).
    pub awaiting_confirmation: Vec<MissingRoot>,
    /// Latest progress of the running scan.
    pub progress: Option<ScanProgress>,
}

/// What the queue reports. Delivered on the worker thread; keep handlers short (forward to the UI).
#[derive(Debug, Clone, PartialEq)]
pub enum ScanEvent {
    /// The queue changed (started, finished, enqueued, cancelled, a missing root resolved).
    Queue(QueueSnapshot),
    /// Progress of the running scan (at most every [`super::ScanConfig::progress_interval`]).
    Progress(ScanProgress),
    /// A scan finished (any outcome).
    Finished(ScanReport),
}

/// Result of [`ScanQueue::enqueue`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Enqueued {
    /// Added to the end of the queue.
    Queued,
    /// Already waiting; nothing changed.
    AlreadyQueued,
    /// Being scanned right now; nothing changed.
    Running,
}

struct State {
    pending: VecDeque<RootId>,
    running: Option<(RootId, Arc<AtomicBool>)>,
    awaiting: Vec<MissingRoot>,
    progress: Option<ScanProgress>,
    shutdown: bool,
}

type Listener = Box<dyn Fn(ScanEvent) + Send + Sync>;

struct Shared {
    ctx: ScanContext,
    state: Mutex<State>,
    wake: Condvar,
    listener: Listener,
}

impl Shared {
    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|p| p.into_inner())
    }

    fn snapshot(&self) -> QueueSnapshot {
        let s = self.lock();
        QueueSnapshot {
            running: s.running.as_ref().map(|(r, _)| *r),
            pending: s.pending.iter().copied().collect(),
            awaiting_confirmation: s.awaiting.clone(),
            progress: s.progress.clone(),
        }
    }

    fn emit_queue(&self) {
        (self.listener)(ScanEvent::Queue(self.snapshot()));
    }
}

/// The scan job queue (see the module docs). Dropping it cancels the running scan and waits for it to stop.
pub struct ScanQueue {
    shared: Arc<Shared>,
    worker: Option<JoinHandle<()>>,
}

impl std::fmt::Debug for ScanQueue {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ScanQueue")
            .field("state", &self.shared.snapshot())
            .finish_non_exhaustive()
    }
}

impl ScanQueue {
    /// Starts the worker. It first removes spool files left by a previous run (crash or kill mid-scan).
    pub fn start(ctx: ScanContext, listener: impl Fn(ScanEvent) + Send + Sync + 'static) -> Self {
        let shared = Arc::new(Shared {
            ctx,
            state: Mutex::new(State {
                pending: VecDeque::new(),
                running: None,
                awaiting: Vec::new(),
                progress: None,
                shutdown: false,
            }),
            wake: Condvar::new(),
            listener: Box::new(listener),
        });
        let worker_shared = Arc::clone(&shared);
        let worker = std::thread::Builder::new()
            .name("vc-scan-queue".into())
            .spawn(move || worker(&worker_shared))
            .ok();
        Self { shared, worker }
    }

    /// The context scans run with.
    pub fn context(&self) -> &ScanContext {
        &self.shared.ctx
    }

    /// Queues a scan of `root` unless it is already queued or running. A root awaiting confirmation that is queued
    /// again leaves that state (e.g. the user reconnected / restored the folder).
    pub fn enqueue(&self, root: RootId) -> Enqueued {
        let result = {
            let mut s = self.shared.lock();
            if s.running.as_ref().is_some_and(|(r, _)| *r == root) {
                Enqueued::Running
            } else if s.pending.contains(&root) {
                Enqueued::AlreadyQueued
            } else {
                s.awaiting.retain(|m| m.root_id != root);
                s.pending.push_back(root);
                Enqueued::Queued
            }
        };
        if result == Enqueued::Queued {
            self.shared.wake.notify_all();
            self.shared.emit_queue();
        }
        result
    }

    /// Cancels `root`: removed from the queue, or the running scan stops after the items in flight. Returns whether
    /// anything was cancelled.
    pub fn cancel(&self, root: RootId) -> bool {
        let hit = {
            let mut s = self.shared.lock();
            let before = s.pending.len();
            s.pending.retain(|r| *r != root);
            let mut hit = s.pending.len() != before;
            if let Some((r, flag)) = &s.running
                && *r == root
            {
                flag.store(true, Ordering::Relaxed);
                hit = true;
            }
            hit
        };
        if hit {
            self.shared.emit_queue();
        }
        hit
    }

    /// Empties the queue and cancels the running scan.
    pub fn cancel_all(&self) {
        {
            let mut s = self.shared.lock();
            s.pending.clear();
            if let Some((_, flag)) = &s.running {
                flag.store(true, Ordering::Relaxed);
            }
        }
        self.shared.emit_queue();
    }

    /// Records that a root's folder is missing from an online drive (found by the drive watcher or a fresh check, not
    /// by a scan), so the user's decision goes through [`ScanQueue::resolve_missing_root`] like any other. Does
    /// nothing (returns `false`) when the root is queued, being scanned, or already awaiting a decision.
    pub fn note_missing_root(&self, root: RootId, path: PathBuf) -> bool {
        let added = {
            let mut s = self.shared.lock();
            let busy = s.pending.contains(&root)
                || s.running.as_ref().is_some_and(|(r, _)| *r == root)
                || s.awaiting.iter().any(|m| m.root_id == root);
            if !busy {
                s.awaiting.push(MissingRoot {
                    root_id: root,
                    path,
                });
            }
            !busy
        };
        if added {
            self.shared.emit_queue();
        }
        added
    }

    /// The current state.
    pub fn snapshot(&self) -> QueueSnapshot {
        self.shared.snapshot()
    }

    /// The user decided about a root whose folder vanished: `remove` deletes the root with its locations and
    /// collects the audio no other root holds (the search index is updated); otherwise it is kept as it is. Refused
    /// unless the root is awaiting a decision (see [`QueueSnapshot::awaiting_confirmation`]), and a removal is also
    /// refused unless the folder is still missing right now (re-checked here: the drive may have been unplugged or the
    /// folder restored since the scan), so nothing is deleted from a stale prompt.
    ///
    /// **Blocking** on a removal: resolves the root's volume (see [`root_status`]).
    pub fn resolve_missing_root(
        &self,
        root: RootId,
        remove: bool,
    ) -> Result<Option<GcReport>, ResolveMissingError> {
        self.check_awaiting(root)?;
        let report = if remove {
            let store = Store::open(&self.shared.ctx.db_path)?;
            let missing = root_status(&store, &*self.shared.ctx.volumes, root)?
                .is_some_and(|status| matches!(status.state, RootState::Missing { .. }));
            if !missing {
                return Err(ResolveMissingError::NotMissing);
            }
            // Claim the decision (the state may have changed while the volume was resolved).
            let claimed = {
                let mut s = self.shared.lock();
                Self::check_awaiting_in(&s, root)?;
                let claimed: Vec<MissingRoot> =
                    s.awaiting.extract_if(.., |m| m.root_id == root).collect();
                claimed
            };
            let report = match store.remove_root(root) {
                Ok(report) => report,
                Err(e) => {
                    // Still undecided: ask again.
                    self.shared.lock().awaiting.extend(claimed);
                    return Err(e.into());
                }
            };
            if let Some(index) = &self.shared.ctx.index {
                let _ = index.commit_gc(&store, &report);
            }
            Some(report)
        } else {
            self.shared.lock().awaiting.retain(|m| m.root_id != root);
            None
        };
        self.shared.emit_queue();
        Ok(report)
    }

    fn check_awaiting(&self, root: RootId) -> Result<(), ResolveMissingError> {
        Self::check_awaiting_in(&self.shared.lock(), root)
    }

    fn check_awaiting_in(s: &State, root: RootId) -> Result<(), ResolveMissingError> {
        if s.pending.contains(&root) || s.running.as_ref().is_some_and(|(r, _)| *r == root) {
            return Err(ResolveMissingError::Busy);
        }
        if !s.awaiting.iter().any(|m| m.root_id == root) {
            return Err(ResolveMissingError::NotAwaiting);
        }
        Ok(())
    }

    /// Cancels everything and waits for the worker to stop (closing the app mid-scan is safe: groups are committed
    /// atomically and the next scan resumes).
    pub fn shutdown(mut self) {
        self.stop();
    }

    fn stop(&mut self) {
        {
            let mut s = self.shared.lock();
            s.shutdown = true;
            s.pending.clear();
            if let Some((_, flag)) = &s.running {
                flag.store(true, Ordering::Relaxed);
            }
        }
        self.shared.wake.notify_all();
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

impl Drop for ScanQueue {
    fn drop(&mut self) {
        self.stop();
    }
}

fn worker(shared: &Shared) {
    suppress_error_dialogs();
    // Leftovers of a crash; failing to clear them is harmless (they are only disk space).
    let _ = shared.ctx.spool.clear_stale();
    loop {
        let (root, cancel) = {
            let mut s = shared.lock();
            while s.pending.is_empty() && !s.shutdown {
                s = shared.wake.wait(s).unwrap_or_else(|p| p.into_inner());
            }
            if s.shutdown {
                return;
            }
            let Some(root) = s.pending.pop_front() else {
                continue;
            };
            let cancel = Arc::new(AtomicBool::new(false));
            s.running = Some((root, Arc::clone(&cancel)));
            s.progress = None;
            (root, cancel)
        };
        shared.emit_queue();
        let on_progress = |p: &ScanProgress| {
            shared.lock().progress = Some(p.clone());
            (shared.listener)(ScanEvent::Progress(p.clone()));
        };
        // A bug in a scan must not take the queue down with it: report it as a failed scan and carry on.
        let report = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            scan_root(&shared.ctx, root, &cancel, &on_progress)
        }))
        .unwrap_or_else(|panic| {
            let what = panic
                .downcast_ref::<&str>()
                .map(|s| (*s).to_owned())
                .or_else(|| panic.downcast_ref::<String>().cloned())
                .unwrap_or_default();
            let mut progress = ScanProgress::new(root);
            progress.phase = super::ScanPhase::Done;
            ScanReport {
                root_id: root,
                outcome: super::ScanOutcome::Failed {
                    error: format!("internal error: {what}"),
                },
                progress,
                elapsed: std::time::Duration::ZERO,
                missing_path: None,
            }
        });
        {
            let mut s = shared.lock();
            s.running = None;
            s.progress = None;
            if let Some(path) = &report.missing_path {
                s.awaiting.retain(|m| m.root_id != root);
                s.awaiting.push(MissingRoot {
                    root_id: root,
                    path: path.clone(),
                });
            }
        }
        (shared.listener)(ScanEvent::Finished(report));
        shared.emit_queue();
    }
}
