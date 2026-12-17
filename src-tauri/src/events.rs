//! Typed events the backend pushes to the UI (generated into `src/bindings.ts` as `events.*`).

use serde::{Deserialize, Serialize};
use specta::Type;
use tauri_specta::Event;

use crate::dto::{
    EngineStateDto, ModelProgressDto, ModelStatusDto, ModelUpdateDto, RebindProposalDto,
    ScanFinishedDto, ScanProgressDto, ScanQueueDto,
};

/// Progress of a model download, verification or import (at most about 10 per second, plus one per file).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type, Event)]
pub struct ModelDownloadProgress {
    /// The progress report.
    pub progress: ModelProgressDto,
}

/// A model's status changed (a download, import or verification finished or failed).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type, Event)]
pub struct ModelStatusChanged {
    /// The new status.
    pub status: ModelStatusDto,
}

/// The search engine changed phase (model missing / loading / ready / failed) or loaded a new device.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Type, Event)]
pub struct EngineStateChanged {
    /// The new state.
    pub state: EngineStateDto,
}

/// The model update prompt or its progress changed (VC-21).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type, Event)]
pub struct ModelUpdateChanged {
    /// The new state.
    pub update: ModelUpdateDto,
}

/// A root became available, or its path changed (drive letter).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type, Event)]
pub struct RootOnline {
    /// The root.
    pub root_id: i64,
    /// Where it is now.
    pub path: String,
}

/// A root's drive went away (reported after two polls, so a spinning-up USB disk does not flap).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type, Event)]
pub struct RootOffline {
    /// The root.
    pub root_id: i64,
    /// The drive to name in "Connect {volume_label}".
    pub volume_label: String,
}

/// The drive is connected but the root folder is gone. Nothing is deleted; ask the user.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type, Event)]
pub struct RootMissing {
    /// The root.
    pub root_id: i64,
    /// Where the folder was expected.
    pub path: String,
}

/// The root is readable on a drive that only looks like the stored one: ask "Is {label} at {base_path} the same disk
/// as before?" and call `rebind_confirm`. Until then it is never pruned.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type, Event)]
pub struct RootUnconfirmed {
    /// The root.
    pub root_id: i64,
    /// Where the folder is on the look-alike drive.
    pub path: String,
    /// The drive to confirm.
    pub rebind: RebindProposalDto,
}

/// Why the library changed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "snake_case")]
pub enum LibraryChange {
    /// A root was added (it may have absorbed others).
    RootAdded,
    /// A root was removed.
    RootRemoved,
    /// A drive was rebound to a new volume id.
    VolumeRebound,
    /// A pack's Music / SFX override changed.
    PackOverride,
    /// A scan finished (tracks were added, updated or removed; track counts and last-scanned times changed).
    Scan,
    /// A running scan made more tracks searchable (sent now and then, not per file); nothing was removed.
    NewTracks,
    /// The library switched to a new model (VC-21): results and scores of earlier searches are stale.
    ModelSwapped,
}

/// Roots, tracks or groups changed: refresh lists (roots, packs, shortlist, current results).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type, Event)]
pub struct LibraryChanged {
    /// What happened.
    pub reason: LibraryChange,
}

/// Which step of preparing a track is running.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "snake_case")]
pub enum PrepareStage {
    /// Copying a nested pack's inner zip ("Preparing pack...", about 10 s the first time on a USB HDD).
    PreparingPack,
    /// Extracting the track itself.
    Extracting,
}

/// Progress of `prepare_audio` / `reveal_audio` / `extract_audio_to` for a track inside a zip.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type, Event)]
pub struct PreparePackProgress {
    /// The `request_id` the command was called with.
    pub request_id: String,
    /// The audio being prepared.
    pub audio_id: i64,
    /// Current step.
    pub stage: PrepareStage,
    /// Bytes written so far.
    pub done: u64,
    /// Bytes to write in this step.
    pub total: u64,
}

/// The scan queue changed (a scan was queued, started, finished or cancelled; a missing root awaits a decision).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type, Event)]
pub struct ScanQueue {
    /// The queue now.
    pub queue: ScanQueueDto,
}

/// Progress of the running scan (at most 10 per second).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type, Event)]
pub struct ScanProgress {
    /// The counters.
    pub progress: ScanProgressDto,
}

/// A scan ended (any outcome).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type, Event)]
pub struct ScanFinished {
    /// How it ended.
    pub result: ScanFinishedDto,
}

/// Every event, for [`crate::host::Host::emit`].
#[derive(Debug, Clone, PartialEq)]
pub enum AppEvent {
    /// See [`ModelDownloadProgress`].
    ModelProgress(ModelDownloadProgress),
    /// See [`ModelStatusChanged`].
    ModelStatus(ModelStatusChanged),
    /// See [`EngineStateChanged`].
    EngineState(EngineStateChanged),
    /// See [`RootOnline`].
    RootOnline(RootOnline),
    /// See [`RootOffline`].
    RootOffline(RootOffline),
    /// See [`RootMissing`].
    RootMissing(RootMissing),
    /// See [`RootUnconfirmed`].
    RootUnconfirmed(RootUnconfirmed),
    /// See [`LibraryChanged`].
    LibraryChanged(LibraryChanged),
    /// See [`PreparePackProgress`].
    PreparePack(PreparePackProgress),
    /// See [`ScanQueue`].
    ScanQueue(ScanQueue),
    /// See [`ScanProgress`].
    ScanProgress(ScanProgress),
    /// See [`ScanFinished`].
    ScanFinished(ScanFinished),
    /// See [`ModelUpdateChanged`].
    ModelUpdate(ModelUpdateChanged),
}
