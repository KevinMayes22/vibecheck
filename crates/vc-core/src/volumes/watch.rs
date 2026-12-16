//! Change detection: diff root states between polls and emit online/offline/missing events.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender, TryRecvError};
use std::thread::JoinHandle;
use std::time::Duration;

use super::{
    PendingRebind, Result, RootState, RootStatus, RootsSnapshot, VolumeProvider,
    suppress_error_dialogs,
};
use crate::store::RootId;

/// How often [`RootWatcher`] polls by default.
pub const DEFAULT_POLL_INTERVAL: Duration = Duration::from_secs(3);

/// Shortest poll interval [`RootWatcher`] accepts; shorter ones are raised to it.
pub const MIN_POLL_INTERVAL: Duration = Duration::from_millis(100);

/// Consecutive offline polls before a root is reported offline, so a USB disk that briefly
/// answers "not ready" while spinning up does not flap offline and back.
pub const OFFLINE_AFTER_POLLS: u32 = 2;

/// How long dropping or stopping a [`RootWatcher`] waits for its thread before detaching it.
pub const STOP_TIMEOUT: Duration = Duration::from_secs(2);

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
    /// The root's volume went away (or became unreadable), for [`OFFLINE_AFTER_POLLS`] polls.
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
    /// The root is readable on a look-alike volume (same serial and label, other key): ask the
    /// user whether it is the same disk ([`super::confirm_rebind`]); never prune before.
    RootUnconfirmed {
        /// The root.
        root_id: RootId,
        /// Where the folder is on the look-alike volume.
        path: PathBuf,
        /// The rebind to propose.
        rebind: PendingRebind,
    },
}

#[derive(Debug)]
struct Tracked {
    /// The last state an event (or the baseline) reported.
    reported: RootState,
    /// Consecutive offline polls not reported yet.
    offline_polls: u32,
}

/// Remembers the last state of each root and turns new statuses into events. The first status
/// seen for a root is its baseline and emits nothing (callers read the initial state with
/// [`super::root_statuses`]); roots that disappear from the list are forgotten. Going offline is
/// reported after [`OFFLINE_AFTER_POLLS`] consecutive offline statuses; a root that comes back
/// before that emits nothing (or `RootOnline` if its path changed).
#[derive(Debug, Default)]
pub struct RootTracker {
    last: HashMap<RootId, Tracked>,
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
            let tracked = match self.last.remove(&id) {
                None => Tracked {
                    reported: status.state.clone(),
                    offline_polls: 0,
                },
                Some(prev) if status.state.is_offline() && !prev.reported.is_offline() => {
                    let offline_polls = prev.offline_polls + 1;
                    if offline_polls >= OFFLINE_AFTER_POLLS {
                        events.push(RootEvent::RootOffline {
                            root_id: id,
                            volume_label: status.volume_label.clone(),
                        });
                        Tracked {
                            reported: status.state.clone(),
                            offline_polls: 0,
                        }
                    } else {
                        Tracked {
                            offline_polls,
                            ..prev
                        }
                    }
                }
                Some(prev) => {
                    events.extend(transition(&prev.reported, status));
                    Tracked {
                        reported: status.state.clone(),
                        offline_polls: 0,
                    }
                }
            };
            next.insert(id, tracked);
        }
        self.last = next;
        events
    }
}

/// The event for a change from `prev` to a state that is not a new offline one.
fn transition(prev: &RootState, now: &RootStatus) -> Option<RootEvent> {
    let root_id = now.root.id;
    match (&now.state, prev) {
        (RootState::Online { path }, RootState::Online { path: old }) if path == old => None,
        (RootState::Online { path }, _) => Some(RootEvent::RootOnline {
            root_id,
            path: path.clone(),
        }),
        (RootState::Unconfirmed { .. }, old) if now.state == *old => None,
        (RootState::Unconfirmed { path, rebind }, _) => Some(RootEvent::RootUnconfirmed {
            root_id,
            path: path.clone(),
            rebind: rebind.clone(),
        }),
        (RootState::Missing { .. }, RootState::Missing { .. }) => None,
        (RootState::Missing { path }, _) => Some(RootEvent::RootMissing {
            root_id,
            path: path.clone(),
        }),
        (RootState::Offline | RootState::Unreadable { .. }, _) => None,
    }
}

/// Background thread polling root states and sending [`RootEvent`]s. Stops when dropped, when
/// [`RootWatcher::stop`] is called, or when the event receiver is dropped. A poll whose snapshot or
/// volume enumeration fails is skipped (no events), so a transient error never reports roots
/// offline.
///
/// A poll can block on network I/O (an unreachable share holding a root). Dropping or stopping
/// the watcher never waits longer than [`STOP_TIMEOUT`]: a thread still blocked then is detached,
/// exits by itself when the call returns, and sends nothing more.
#[derive(Debug)]
pub struct RootWatcher {
    stop: Option<Sender<()>>,
    /// Disconnects when the thread exits.
    done: Option<Receiver<()>>,
    thread: Option<JoinHandle<()>>,
}

impl RootWatcher {
    /// Start polling every `interval` (at least [`MIN_POLL_INTERVAL`]). `load` reads the current
    /// roots (e.g. `RootsSnapshot::load` on a store the app shares), so newly added or removed
    /// roots are picked up on the next poll. The first poll is a baseline and emits no events.
    /// The thread suppresses "no disk" error dialogs ([`suppress_error_dialogs`]).
    pub fn spawn<F>(
        provider: Arc<dyn VolumeProvider>,
        mut load: F,
        interval: Duration,
    ) -> std::io::Result<(Self, Receiver<RootEvent>)>
    where
        F: FnMut() -> Result<RootsSnapshot> + Send + 'static,
    {
        let interval = interval.max(MIN_POLL_INTERVAL);
        let (events_tx, events_rx) = mpsc::channel();
        let (stop_tx, stop_rx) = mpsc::channel::<()>();
        let (done_tx, done_rx) = mpsc::channel::<()>();
        let thread = std::thread::Builder::new()
            .name("vc-volume-watch".into())
            .spawn(move || {
                let _done = done_tx;
                suppress_error_dialogs();
                // A stop request (or a dropped watcher) ends the loop.
                let stopped = || !matches!(stop_rx.try_recv(), Err(TryRecvError::Empty));
                let mut tracker = RootTracker::new();
                loop {
                    let polled = load().and_then(|s| s.resolve(provider.as_ref()));
                    // The poll may have blocked for a long time: never report after a stop.
                    if stopped() {
                        return;
                    }
                    if let Ok(statuses) = polled {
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
                done: Some(done_rx),
                thread: Some(thread),
            },
            events_rx,
        ))
    }

    /// Stop the thread and wait for it, at most [`STOP_TIMEOUT`]. Returns `false` if it was still
    /// blocked in a poll and was detached instead.
    pub fn stop(mut self) -> bool {
        self.shutdown()
    }

    fn shutdown(&mut self) -> bool {
        if let Some(stop) = self.stop.take() {
            let _ = stop.send(());
        }
        let finished = match self.done.take() {
            Some(done) => !matches!(
                done.recv_timeout(STOP_TIMEOUT),
                Err(RecvTimeoutError::Timeout)
            ),
            None => true,
        };
        if let Some(thread) = self.thread.take()
            && finished
        {
            let _ = thread.join();
        }
        finished
    }
}

impl Drop for RootWatcher {
    fn drop(&mut self) {
        self.shutdown();
    }
}
