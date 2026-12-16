//! Change detection: diff root states between polls and emit online/offline/missing events.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::thread::JoinHandle;
use std::time::Duration;

use super::{Result, RootState, RootStatus, RootsSnapshot, VolumeProvider};
use crate::store::RootId;

/// How often [`RootWatcher`] polls by default.
pub const DEFAULT_POLL_INTERVAL: Duration = Duration::from_secs(3);

/// A root changed state (consumed by the app shell and auto-rescan).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RootEvent {
    /// The root became available, or its path changed (drive letter) while online.
    RootOnline {
        /// The root.
        root_id: RootId,
        /// Its current absolute path.
        path: PathBuf,
    },
    /// The root's volume went away (or became unreadable).
    RootOffline {
        /// The root.
        root_id: RootId,
        /// Volume name to show.
        volume_label: String,
    },
    /// The volume is online but the root folder vanished: ask the user, delete nothing.
    RootMissing {
        /// The root.
        root_id: RootId,
        /// Where the folder was expected.
        path: PathBuf,
    },
}

/// Remembers the last state of each root and turns new statuses into events. The first status
/// seen for a root is its baseline and emits nothing (callers read the initial state with
/// [`super::root_statuses`]); roots that disappear from the list are forgotten.
#[derive(Debug, Default)]
pub struct RootTracker {
    last: HashMap<RootId, RootState>,
}

impl RootTracker {
    /// An empty tracker.
    pub fn new() -> Self {
        Self::default()
    }

    /// Apply the current statuses and return what changed, in status order.
    pub fn update(&mut self, statuses: &[RootStatus]) -> Vec<RootEvent> {
        let mut events = Vec::new();
        let mut next = HashMap::with_capacity(statuses.len());
        for status in statuses {
            let id = status.root.id;
            if let Some(prev) = self.last.get(&id)
                && let Some(event) = transition(prev, status)
            {
                events.push(event);
            }
            next.insert(id, status.state.clone());
        }
        self.last = next;
        events
    }
}

fn transition(prev: &RootState, now: &RootStatus) -> Option<RootEvent> {
    let root_id = now.root.id;
    match (&now.state, prev) {
        (RootState::Online { path }, RootState::Online { path: old }) if path == old => None,
        (RootState::Online { path }, _) => Some(RootEvent::RootOnline {
            root_id,
            path: path.clone(),
        }),
        (RootState::Missing { .. }, RootState::Missing { .. }) => None,
        (RootState::Missing { path }, _) => Some(RootEvent::RootMissing {
            root_id,
            path: path.clone(),
        }),
        (
            RootState::Offline | RootState::Unreadable { .. },
            RootState::Online { .. } | RootState::Missing { .. },
        ) => Some(RootEvent::RootOffline {
            root_id,
            volume_label: now.volume_label.clone(),
        }),
        (RootState::Offline | RootState::Unreadable { .. }, _) => None,
    }
}

/// Background thread polling root states and sending [`RootEvent`]s. Stops when dropped, when
/// [`RootWatcher::stop`] is called, or when the event receiver is dropped. A poll whose snapshot or
/// volume enumeration fails is skipped (no events), so a transient error never reports roots
/// offline.
#[derive(Debug)]
pub struct RootWatcher {
    stop: Option<Sender<()>>,
    thread: Option<JoinHandle<()>>,
}

impl RootWatcher {
    /// Start polling. `load` reads the current roots (e.g. `RootsSnapshot::load` on a store the
    /// app shares), so newly added or removed roots are picked up on the next poll. The first poll
    /// is a baseline and emits no events.
    pub fn spawn<F>(
        provider: Arc<dyn VolumeProvider>,
        mut load: F,
        interval: Duration,
    ) -> std::io::Result<(Self, Receiver<RootEvent>)>
    where
        F: FnMut() -> Result<RootsSnapshot> + Send + 'static,
    {
        let (events_tx, events_rx) = mpsc::channel();
        let (stop_tx, stop_rx) = mpsc::channel::<()>();
        let thread = std::thread::Builder::new()
            .name("vc-volume-watch".into())
            .spawn(move || {
                let mut tracker = RootTracker::new();
                loop {
                    if let Ok(statuses) = load().and_then(|s| s.resolve(provider.as_ref())) {
                        for event in tracker.update(&statuses) {
                            if events_tx.send(event).is_err() {
                                return;
                            }
                        }
                    }
                    match stop_rx.recv_timeout(interval) {
                        Err(RecvTimeoutError::Timeout) => {}
                        Ok(()) | Err(RecvTimeoutError::Disconnected) => return,
                    }
                }
            })?;
        Ok((
            Self {
                stop: Some(stop_tx),
                thread: Some(thread),
            },
            events_rx,
        ))
    }

    /// Stop the thread and wait for it.
    pub fn stop(mut self) {
        self.shutdown();
    }

    fn shutdown(&mut self) {
        if let Some(stop) = self.stop.take() {
            let _ = stop.send(());
        }
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

impl Drop for RootWatcher {
    fn drop(&mut self) {
        self.shutdown();
    }
}
