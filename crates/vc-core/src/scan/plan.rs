//! Messages between the pipeline stages and the per-scan state they share.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, MutexGuard};

use super::ScanConfig;
use super::budget::Permit;
use super::progress::Tracker;
use crate::audio::{LoadedSource, Tags};
use crate::store::{
    ContainerId, Generation, GroupType, LocationId, LocationSource, RootId, Store, WindowEmbedding,
};

/// Identifies a group plan within one scan.
pub(crate) type GroupKey = u64;

/// Why a member could not be recorded. `retry` marks transient causes (I/O, free space): the zip holding it is then
/// not marked complete, so the next scan reads it again.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ItemError {
    pub message: String,
    pub retry: bool,
    /// The content itself cannot be decoded (corrupt or unsupported), as opposed to an I/O or model problem.
    pub bad_content: bool,
}

impl ItemError {
    pub fn new(message: impl Into<String>, retry: bool) -> Self {
        Self {
            message: message.into(),
            retry,
            bad_content: false,
        }
    }

    /// Marks the error as caused by the content (see [`ItemError::bad_content`]).
    pub fn content(mut self) -> Self {
        self.bad_content = true;
        self
    }

    pub fn from_audio(e: &crate::audio::AudioError) -> Self {
        let io = matches!(e, crate::audio::AudioError::Io(_));
        let error = Self::new(e.to_string(), io);
        if io { error } else { error.content() }
    }

    pub fn from_archive(e: &crate::archive::ArchiveError) -> Self {
        use crate::archive::ArchiveError as A;
        use crate::audio::AudioError;
        let retry = matches!(
            e,
            A::Io(_)
                | A::InsufficientSpace { .. }
                | A::Changed { .. }
                | A::Audio(AudioError::Io(_))
        );
        Self::new(e.to_string(), retry)
    }
}

/// A member's state when its group plan is sent to the writer.
#[derive(Debug)]
pub(crate) enum MemberState {
    /// Identity known; nothing to decode (already embedded, scheduled elsewhere in this scan, or a song version).
    Ready,
    /// Sent to the decode pool; the result follows as [`ToWriter::Member`].
    Pending,
    /// Could not be read; the writer records the error.
    Failed(ItemError),
}

/// One file of a group.
#[derive(Debug)]
pub(crate) struct MemberPlan {
    pub source: LocationSource,
    /// Root-relative path, or `zip > entry` / `zip > inner zip > entry`.
    pub display: String,
    /// Size of the file / entry (location) and of the content (audio).
    pub size: i64,
    pub mtime: i64,
    pub crc32: u32,
    pub label: String,
    pub sort: i64,
    pub is_main: bool,
    /// The location stored for this place before the scan, if any (kept seen when the member fails).
    pub existing: Option<LocationId>,
    /// The content was found elsewhere (already embedded or scheduled): counted as a duplicate.
    pub duplicate: bool,
    pub state: MemberState,
}

/// A song / take group / single to record once its pending members are embedded.
#[derive(Debug)]
pub(crate) struct GroupPlan {
    pub key: GroupKey,
    pub group_type: GroupType,
    pub name: String,
    pub pack: String,
    /// [`crate::archive::grouping::ancestors`] parts of each member (the kind comes from the first one that is
    /// recorded, with its duration).
    pub parts: Vec<Vec<String>>,
    /// The zip (on-disk or inner) the members are entries of; its completion waits for this group.
    pub container: Option<ContainerId>,
    /// The on-disk zip scan errors are filed under.
    pub error_container: Option<ContainerId>,
    pub members: Vec<MemberPlan>,
}

/// Decoded and embedded content of one member.
#[derive(Debug)]
pub(crate) struct Decoded {
    pub duration_secs: f64,
    pub sample_rate: u32,
    pub tags: Tags,
    pub windows: Vec<WindowEmbedding>,
}

#[derive(Debug)]
pub(crate) enum MemberResult {
    Embedded(Decoded),
    Failed(ItemError),
    Cancelled,
}

#[derive(Debug)]
pub(crate) enum ToWriter {
    /// A zip is being read; `parent` is the on-disk zip of an inner zip.
    ContainerOpened {
        id: ContainerId,
        parent: Option<ContainerId>,
    },
    Group(GroupPlan),
    Member {
        group: GroupKey,
        member: usize,
        result: MemberResult,
    },
    /// Every group of the zip has been sent. `stat` is what [`Store::complete_container`] records once they are all
    /// committed; `None` (or a `retry` failure) leaves the zip to be read again next time.
    ContainerDone {
        id: ContainerId,
        stat: Option<(i64, i64)>,
        retry: bool,
    },
}

/// Loaded bytes of a member to decode.
pub(crate) struct DecodeJob {
    pub group: GroupKey,
    pub member: usize,
    pub loaded: LoadedSource,
    pub ext: Option<String>,
    pub permit: Permit,
}

/// Features of a member's windows, `[windows, 1001 * 64]`.
pub(crate) struct EmbedJob {
    pub group: GroupKey,
    pub member: usize,
    pub duration_secs: f64,
    pub sample_rate: u32,
    pub tags: Tags,
    pub starts: Vec<f32>,
    pub features: Vec<f32>,
    pub permit: Permit,
}

/// State of one scan shared by its threads.
pub(crate) struct ScanShared<'a> {
    store: Mutex<Store>,
    pub root: RootId,
    pub generation: Generation,
    pub model_id: String,
    /// Re-plan every group (the root was last grouped with older rules): unchanged zips are opened and unchanged
    /// groups are committed again with the current pack / kind rules. Nothing is re-embedded because of it.
    pub replan: bool,
    pub config: &'a ScanConfig,
    pub tracker: Tracker<'a>,
    user_cancel: &'a AtomicBool,
    abort: AtomicBool,
    fatal: Mutex<Option<String>>,
}

impl<'a> ScanShared<'a> {
    pub fn new(
        store: Store,
        root: RootId,
        generation: Generation,
        model_id: String,
        config: &'a ScanConfig,
        tracker: Tracker<'a>,
        user_cancel: &'a AtomicBool,
    ) -> Self {
        Self {
            store: Mutex::new(store),
            root,
            generation,
            model_id,
            replan: false,
            config,
            tracker,
            user_cancel,
            abort: AtomicBool::new(false),
            fatal: Mutex::new(None),
        }
    }

    /// Sets [`ScanShared::replan`].
    #[must_use]
    pub fn with_replan(mut self, replan: bool) -> Self {
        self.replan = replan;
        self
    }

    pub fn store(&self) -> MutexGuard<'_, Store> {
        self.store.lock().unwrap_or_else(|p| p.into_inner())
    }

    /// Cancelled by the user or aborted by a fatal error.
    pub fn stopped(&self) -> bool {
        self.user_cancel.load(Ordering::Relaxed) || self.abort.load(Ordering::Relaxed)
    }

    pub fn user_cancelled(&self) -> bool {
        self.user_cancel.load(Ordering::Relaxed)
    }

    /// A failure that makes the rest of the scan pointless (the database is unusable): stop everything.
    pub fn fail(&self, message: String) {
        let mut fatal = self.fatal.lock().unwrap_or_else(|p| p.into_inner());
        fatal.get_or_insert(message);
        self.abort.store(true, Ordering::Relaxed);
    }

    pub fn fatal(&self) -> Option<String> {
        self.fatal.lock().unwrap_or_else(|p| p.into_inner()).clone()
    }

    /// Records a scan error for the root (store failures here are fatal).
    pub fn record_error(&self, container: Option<ContainerId>, location: &str, message: &str) {
        let result =
            self.store()
                .add_scan_error_in(self.root, container, location, message, unix_now());
        if let Err(e) = result {
            self.fail(format!("cannot record a scan error: {e}"));
        }
        self.tracker.update(|p| p.errors += 1);
    }
}

/// Seconds since the Unix epoch (negative before it).
pub(crate) fn unix_secs(t: std::time::SystemTime) -> i64 {
    match t.duration_since(std::time::UNIX_EPOCH) {
        Ok(d) => i64::try_from(d.as_secs()).unwrap_or(i64::MAX),
        Err(e) => -i64::try_from(e.duration().as_secs()).unwrap_or(i64::MAX),
    }
}

pub(crate) fn unix_now() -> i64 {
    unix_secs(std::time::SystemTime::now())
}
