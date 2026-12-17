//! Volumes (drives, network shares) and library roots that survive drive-letter changes and
//! unplugging (PLAN section 4, Roots and volumes).
//!
//! # Identity
//! A root is stored as a volume key plus a path relative to that volume ([`crate::store::Root`]).
//! The key goes into `volumes.volume_guid`:
//! * **local volumes**: the volume GUID path, `\\?\Volume{xxxxxxxx-...}\` (GUID lowercased). It
//!   does not change when the drive letter does. The volume serial and label are kept as well;
//!   when a known volume's GUID is no longer mounted but exactly one unknown mounted volume has the
//!   same serial and label (and no other known volume claims it), its roots are
//!   [`RootState::Unconfirmed`]: readable, never pruned, and the rebind is only *proposed*
//!   ([`refresh_volumes`], [`RootAdded::RebindProposed`]) until the user confirms it with
//!   [`confirm_rebind`]. A cloned disk has the same serial and label, so this is never automatic.
//! * **network shares**: `\\server\share` (lowercased), identified by the UNC prefix. Mapped
//!   network drives resolve to their UNC share, so they survive letter changes too. Two names for
//!   one server (`\\nas` and `\\192.168.1.5`, or a DFS path) are different keys: the same
//!   folder added through both is two roots (not detected; add each share one way).
//!
//! [`VolumeProvider::locate`] resolves a path through subst drives, junctions, symlinks and folder
//! mount points to the volume that really holds it, so the same folder reached two ways is one
//! root. Long paths are fine (the provider uses verbatim paths internally).
//!
//! # States and data safety
//! [`RootState`] is what a root looks like right now: online (with its current absolute path),
//! offline (volume or share not present), missing (volume online, folder gone: **ask the user**;
//! nothing is deleted automatically) or unreadable (an I/O error other than "not found", treated
//! like offline), plus unconfirmed (see above). [`RootState::availability`] gives the
//! [`RootAvailability`] the store's prune interlock needs, so only an online, present root on a
//! volume identified by its key can ever be pruned.
//!
//! # Change detection
//! [`RootWatcher`] polls every few seconds ([`DEFAULT_POLL_INTERVAL`]) and sends [`RootEvent`]s
//! (`RootOnline` / `RootOffline` / `RootMissing` / `RootUnconfirmed`) on a channel.
//! [`RootTracker`] is the same diffing logic without a thread, for callers with their own loop.
//!
//! # Blocking
//! Local volume calls are cheap (a USB disk spinning up may take a moment). Anything touching a
//! network share can block for the SMB timeout when the server is gone; each public function says
//! whether it can. Call those off the UI thread. Threads that call [`SystemVolumes`] should call
//! [`suppress_error_dialogs`] once so an empty drive never shows a "no disk" dialog (the watcher
//! thread does).
//!
//! The OS lives behind [`VolumeProvider`]: [`SystemVolumes`] for the real machine and
//! `FakeVolumes` for tests (compiled for this crate's tests, or with the `test-util` feature).

#[cfg(any(test, feature = "test-util"))]
mod fake;
#[allow(unsafe_code)]
mod platform;
mod roots;
#[cfg(test)]
mod tests;
mod watch;

use std::path::{Path, PathBuf};

use crate::store::{RootAvailability, StoreError, relpath};

#[cfg(any(test, feature = "test-util"))]
pub use fake::FakeVolumes;
pub use platform::{SystemVolumes, suppress_error_dialogs};
pub use roots::{
    PendingRebind, RootAdded, RootState, RootStatus, RootsSnapshot, SerialMatch, VolumeMatch,
    VolumeRefresh, add_root, add_root_with, confirm_rebind, match_volumes, refresh_volumes,
    root_status, root_statuses, roots_absorbed_by,
};
pub use watch::{
    DEFAULT_POLL_INTERVAL, MIN_POLL_INTERVAL, OFFLINE_AFTER_POLLS, RootEvent, RootTracker,
    RootWatcher, STOP_TIMEOUT,
};

/// Result alias for volume operations.
pub type Result<T, E = VolumeError> = std::result::Result<T, E>;

/// Errors from volume detection and root management.
#[derive(Debug, thiserror::Error)]
pub enum VolumeError {
    /// The path could not be opened or queried.
    #[error("cannot open {path}: {source}")]
    Io {
        /// The path.
        path: PathBuf,
        /// The OS error.
        source: std::io::Error,
    },
    /// The path exists but its volume has no stable identity (no volume GUID and not a share).
    #[error("cannot identify the drive of {path}: {reason}")]
    Unidentified {
        /// The path.
        path: PathBuf,
        /// Why.
        reason: String,
    },
    /// The path does not exist or is not a folder.
    #[error("{0} is not a folder")]
    NotAFolder(PathBuf),
    /// The folder exists but cannot be read right now.
    #[error("cannot read {path}: {reason}")]
    Unreadable {
        /// The path.
        path: PathBuf,
        /// The OS error text.
        reason: String,
    },
    /// Adding a root below an existing root.
    #[error("already covered by {existing}")]
    Covered {
        /// Current display path of the covering root.
        existing: String,
    },
    /// [`confirm_rebind`] was refused.
    #[error("cannot rebind the volume: {0}")]
    RebindRefused(String),
    /// Volume enumeration failed.
    #[error("cannot list volumes: {0}")]
    Enumerate(std::io::Error),
    /// This platform has no volume provider.
    #[error("drive detection is not supported on this platform")]
    Unsupported,
    /// Store failure.
    #[error(transparent)]
    Store(#[from] StoreError),
}

/// Local disk volume or network share.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum VolumeKind {
    /// A volume of this machine (internal or USB), identified by its volume GUID.
    Local,
    /// An SMB share, identified by `\\server\share`.
    Network,
}

/// A volume as the OS reports it now.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VolumeInfo {
    /// Stable key stored in `volumes.volume_guid` (see the module docs).
    pub key: String,
    /// Volume serial (`XXXX-XXXX`), if known and non-zero.
    pub serial: Option<String>,
    /// Volume label (may be empty).
    pub label: String,
    /// Local or network.
    pub kind: VolumeKind,
    /// Where it is reachable now, best first (drive letter, then folder mount points; for a share
    /// the share path). Empty when a local volume has no mount point: [`VolumeInfo::base_path`]
    /// then falls back to the volume GUID path, which Windows accepts directly.
    pub mount_points: Vec<PathBuf>,
}

impl VolumeInfo {
    /// The path through which files on the volume are reached now.
    pub fn base_path(&self) -> PathBuf {
        self.mount_points
            .first()
            .cloned()
            .unwrap_or_else(|| key_path(&self.key))
    }
}

/// A path split into its volume and the path relative to that volume.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LocatedPath {
    /// The volume holding the path.
    pub volume: VolumeInfo,
    /// Normalised `/`-separated path relative to the volume top (`""` = the top).
    pub rel_path: String,
}

/// Whether a folder is there.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DirState {
    /// The folder exists.
    Present,
    /// Nothing there (or a file instead of a folder).
    Absent,
    /// The OS returned another error (access denied, device not ready, ...).
    Unreadable(String),
}

/// Access to the machine's volumes. Implementations must be cheap enough to poll every few
/// seconds (except network shares, which may block for the SMB timeout when a server is gone).
pub trait VolumeProvider: Send + Sync {
    /// Identify the volume of an existing path and the path relative to it, after resolving
    /// subst drives, mapped drives, junctions, symlinks and mount points. Blocks on network I/O
    /// for a path on a share.
    fn locate(&self, path: &Path) -> Result<LocatedPath>;
    /// Local volumes that are mounted with readable media now. No network I/O.
    fn mounted(&self) -> Result<Vec<VolumeInfo>>;
    /// The network share with this key, if it is reachable now. **Blocks** for the SMB timeout
    /// when the server is gone.
    fn share(&self, key: &str) -> Option<VolumeInfo>;
    /// Whether a folder exists at an absolute path. Blocks on network I/O for a path on a share.
    fn dir_state(&self, path: &Path) -> DirState;
}

/// The stored key of a local volume: `\\?\Volume{guid}\` with the GUID lowercased. Accepts the
/// GUID with or without braces, or a whole volume GUID path.
pub fn local_key(guid: &str) -> String {
    let start = guid.find('{').map_or(0, |i| i + 1);
    let end = guid[start..].find('}').map_or(guid.len(), |i| start + i);
    format!(r"\\?\Volume{{{}}}\", guid[start..end].to_ascii_lowercase())
}

/// The stored key of a network share: `\\server\share`, lowercased.
pub fn network_key(server: &str, share: &str) -> String {
    format!(r"\\{}\{}", server.to_lowercase(), share.to_lowercase())
}

/// Whether a stored key names a local volume or a network share.
pub fn key_kind(key: &str) -> VolumeKind {
    if key.starts_with(r"\\?\") {
        VolumeKind::Local
    } else {
        VolumeKind::Network
    }
}

/// The path of a volume's top directory derived from its key (GUID path or `\\server\share\`).
pub fn key_path(key: &str) -> PathBuf {
    if key.ends_with('\\') {
        PathBuf::from(key)
    } else {
        PathBuf::from(format!("{key}\\"))
    }
}

/// Split a final (canonical) path as returned by `GetFinalPathNameByHandleW` into `(key, rel)`:
/// `\\?\Volume{guid}\rest` (local), `\\?\UNC\server\share\rest` or `\\server\share\rest`
/// (network). Anything else (e.g. `\\?\C:\...`, a volume without a GUID) is `None`.
pub fn split_final_path(path: &str) -> Option<(String, String)> {
    if let Some(rest) = path.strip_prefix(r"\\?\")
        && let Some(rest) = strip_prefix_ignore_case(rest, "Volume{")
    {
        let close = rest.find('}')?;
        let guid = &rest[..close];
        let tail = &rest[close + 1..];
        if !(tail.is_empty() || tail.starts_with('\\')) || guid.is_empty() {
            return None;
        }
        return Some((local_key(guid), relpath::normalize(tail).ok()?));
    }
    let unc = path
        .strip_prefix(r"\\?\")
        .and_then(|rest| strip_prefix_ignore_case(rest, r"UNC\"))
        .or_else(|| {
            path.strip_prefix(r"\\")
                .filter(|rest| !rest.starts_with(['?', '.']))
        })?;
    let mut parts = unc.splitn(3, '\\');
    let server = parts.next().filter(|s| !s.is_empty())?;
    let share = parts.next().filter(|s| !s.is_empty())?;
    let rel = relpath::normalize(parts.next().unwrap_or("")).ok()?;
    Some((network_key(server, share), rel))
}

fn strip_prefix_ignore_case<'a>(s: &'a str, prefix: &str) -> Option<&'a str> {
    let head = s.get(..prefix.len())?;
    head.eq_ignore_ascii_case(prefix)
        .then(|| &s[prefix.len()..])
}

/// [`DirState`] of a real path via `std::fs` ("not found" is absent, any other error unreadable).
pub fn dir_state_of(path: &Path) -> DirState {
    match std::fs::metadata(path) {
        Ok(meta) if meta.is_dir() => DirState::Present,
        Ok(_) => DirState::Absent,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => DirState::Absent,
        Err(err) => DirState::Unreadable(err.to_string()),
    }
}

/// `base` joined with a normalised `/`-separated relative path, one component at a time.
pub fn join_rel(base: &Path, rel: &str) -> PathBuf {
    let mut path = base.to_path_buf();
    for part in rel.split('/').filter(|part| !part.is_empty()) {
        path.push(part);
    }
    path
}

impl RootState {
    /// What the store's prune interlock needs to know. Unreadable counts as offline: rows are kept
    /// and nobody is asked. Unconfirmed (look-alike volume) refuses pruning until
    /// [`confirm_rebind`].
    pub fn availability(&self) -> RootAvailability {
        match self {
            Self::Online { .. } => RootAvailability::Available,
            Self::Unconfirmed { .. } => RootAvailability::VolumeUnconfirmed,
            Self::Offline | Self::Unreadable { .. } => RootAvailability::VolumeOffline,
            Self::Missing { .. } => RootAvailability::RootMissing,
        }
    }

    /// Offline or unreadable: nothing can be read from the root now.
    pub fn is_offline(&self) -> bool {
        matches!(self, Self::Offline | Self::Unreadable { .. })
    }
}
