//! Library roots on top of volume identity: add (with nesting rules), resolve to a current path or
//! a typed offline/missing state, refresh stored volume identity, and confirm rebinds.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use super::{
    DirState, LocatedPath, Result, VolumeError, VolumeInfo, VolumeKind, VolumeProvider, join_rel,
    key_kind,
};
use crate::store::{Root, RootId, Store, StoreError, Volume, VolumeId, relpath};

/// What a root looks like right now.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RootState {
    /// Volume online and folder present, at `path` (current drive letter / mount point).
    Online {
        /// Current absolute path of the root.
        path: PathBuf,
    },
    /// The stored volume is not mounted under its key, but exactly one unknown mounted volume has
    /// the same serial and label and holds the folder, at `path`. It may be the same disk with a
    /// new GUID or a clone of it, so it is **not trusted**: files may be read (scanning without
    /// pruning is fine) but [`RootState::availability`] refuses pruning until the user confirms
    /// with [`confirm_rebind`].
    Unconfirmed {
        /// Where the folder is on the look-alike volume.
        path: PathBuf,
        /// The rebind to propose to the user.
        rebind: PendingRebind,
    },
    /// The volume (or share) is not connected. Its rows are kept.
    Offline,
    /// The volume is online but the folder is gone. Ask the user (remove the root, or keep it);
    /// never delete automatically.
    Missing {
        /// Where the folder was expected.
        path: PathBuf,
    },
    /// The volume is online but the folder could not be checked (access denied, not ready, ...).
    /// Treated like offline.
    Unreadable {
        /// Where the folder was expected.
        path: PathBuf,
        /// OS error text.
        error: String,
    },
}

/// A stored volume that looks like a mounted volume with another key (same serial and label).
/// Nothing is rebound until [`confirm_rebind`] is called with it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PendingRebind {
    /// The stored volume (its roots, tracks and stars would move to the new key).
    pub volume_id: VolumeId,
    /// Key of the mounted look-alike volume (pass it to [`confirm_rebind`]).
    pub key: String,
    /// Its serial.
    pub serial: Option<String>,
    /// Its label.
    pub label: String,
    /// Where it is mounted now (drive letter, or GUID path), for the prompt.
    pub base_path: PathBuf,
}

impl PendingRebind {
    fn new(volume_id: VolumeId, info: &VolumeInfo) -> Self {
        Self {
            volume_id,
            key: info.key.clone(),
            serial: info.serial.clone(),
            label: info.label.clone(),
            base_path: info.base_path(),
        }
    }
}

/// A root with its current state.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RootStatus {
    /// The stored root.
    pub root: Root,
    /// Name to show for the volume ("Connect {volume_label} to play"): the label, or the drive /
    /// share the root was on when it was added, if the label is empty.
    pub volume_label: String,
    /// Current state.
    pub state: RootState,
}

/// Outcome of [`add_root`] / [`add_root_with`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RootAdded {
    /// A new root; `absorbed` roots below it were merged into it (their tracks and embeddings are
    /// kept).
    Added {
        /// The new root.
        root_id: RootId,
        /// Former roots now covered by it.
        absorbed: Vec<RootId>,
        /// Its current absolute path.
        path: PathBuf,
    },
    /// The same folder (possibly reached through another drive letter, subst drive or junction)
    /// is already a root: nothing changed.
    AlreadyAdded {
        /// The existing root.
        root_id: RootId,
        /// Its current absolute path.
        path: PathBuf,
    },
    /// The folder is on an unknown volume that has the serial and label of a stored, unmounted
    /// one: nothing changed. Ask the user whether it is the same disk: if so, [`confirm_rebind`]
    /// and add again; if not (e.g. a cloned disk), add with [`SerialMatch::NewVolume`].
    RebindProposed {
        /// The proposed rebind.
        rebind: PendingRebind,
        /// The folder that was to be added (resolved path).
        path: PathBuf,
    },
}

/// What [`add_root_with`] does when the folder's volume is unknown but has the serial and label
/// of a stored volume that is not mounted.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SerialMatch {
    /// Change nothing and return [`RootAdded::RebindProposed`].
    #[default]
    Propose,
    /// The user said it is a different disk: register it as a new volume. Its key is then known,
    /// so it is never proposed as the stored volume again.
    NewVolume,
}

/// Result of [`refresh_volumes`].
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct VolumeRefresh {
    /// Stored volumes online under their own key (refreshed), sorted.
    pub online: Vec<VolumeId>,
    /// Stored volumes that only look like a mounted volume (serial + label), sorted by volume id:
    /// ask the user, then [`confirm_rebind`]. Not rebound.
    pub proposed: Vec<PendingRebind>,
}

/// How a stored volume was found among the online ones.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VolumeMatch {
    /// The online volume.
    pub info: VolumeInfo,
    /// Found by serial + label only (its key changed, or it is a clone): not trusted until
    /// [`confirm_rebind`].
    pub by_serial: bool,
}

/// Stored volumes and roots, loaded in one go so a poll does not hold the store.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RootsSnapshot {
    /// Known volumes.
    pub volumes: Vec<Volume>,
    /// Library roots.
    pub roots: Vec<Root>,
}

impl RootsSnapshot {
    /// Read volumes and roots from the store.
    pub fn load(store: &Store) -> crate::store::Result<Self> {
        Ok(Self {
            volumes: store.list_volumes()?,
            roots: store.list_roots()?,
        })
    }

    /// The current state of every root (ordered like [`RootsSnapshot::roots`]).
    ///
    /// **Blocking:** enumerates local volumes, and asks the provider for each network share that
    /// holds one of these roots, which can block for the SMB timeout when a server is gone. Call
    /// it off the UI thread.
    pub fn resolve(&self, provider: &dyn VolumeProvider) -> Result<Vec<RootStatus>> {
        let mounted = provider.mounted()?;
        let shares_for: HashSet<VolumeId> = self.roots.iter().map(|r| r.volume_id).collect();
        let matches = match_volumes(&self.volumes, &mounted, provider, &shares_for);
        let volumes: HashMap<VolumeId, &Volume> = self.volumes.iter().map(|v| (v.id, v)).collect();
        Ok(self
            .roots
            .iter()
            .map(|root| {
                let state = match matches.get(&root.volume_id) {
                    None => RootState::Offline,
                    Some(m) => {
                        let path = join_rel(&m.info.base_path(), &root.rel_path);
                        match (provider.dir_state(&path), m.by_serial) {
                            (DirState::Present, false) => RootState::Online { path },
                            (DirState::Absent, false) => RootState::Missing { path },
                            (DirState::Unreadable(error), false) => {
                                RootState::Unreadable { path, error }
                            }
                            (DirState::Present, true) => RootState::Unconfirmed {
                                path,
                                rebind: PendingRebind::new(root.volume_id, &m.info),
                            },
                            // A look-alike volume without the folder says nothing about the stored
                            // one: offline, never "missing" (that would ask to remove the root).
                            (DirState::Absent | DirState::Unreadable(_), true) => {
                                RootState::Offline
                            }
                        }
                    }
                };
                RootStatus {
                    volume_label: display_label(volumes.get(&root.volume_id).copied(), root),
                    root: root.clone(),
                    state,
                }
            })
            .collect())
    }
}

fn display_label(volume: Option<&Volume>, root: &Root) -> String {
    if let Some(volume) = volume
        && !volume.label.trim().is_empty()
    {
        return volume.label.clone();
    }
    // The display path is the resolved path at add time: `E:\Music` -> `E:`;
    // `\\nas\media\Music` -> `\\nas\media`.
    let display = root.display_path.as_str();
    if let Some(rest) = display.strip_prefix(r"\\") {
        let mut parts = rest.splitn(3, ['\\', '/']);
        if let (Some(server), Some(share)) = (parts.next(), parts.next()) {
            return format!(r"\\{server}\{share}");
        }
    }
    display
        .split(['\\', '/'])
        .next()
        .filter(|first| !first.is_empty())
        .unwrap_or(display)
        .to_owned()
}

fn usable_serial(serial: Option<&str>) -> Option<&str> {
    serial
        .map(str::trim)
        .filter(|s| !s.is_empty() && s.chars().any(|c| c.is_ascii_hexdigit() && c != '0'))
}

/// Find each stored volume among the online ones: local volumes by key, falling back to a unique
/// serial + label match (both ways unique, and only to a volume whose key is not known yet;
/// reported with `by_serial` and never trusted on its own); network shares by asking the provider,
/// only for the volume ids in `shares_for`.
///
/// **Blocking:** each share looked up can block for the SMB timeout when its server is gone; with
/// no network volume in `shares_for` this does no I/O.
pub fn match_volumes(
    stored: &[Volume],
    mounted: &[VolumeInfo],
    provider: &dyn VolumeProvider,
    shares_for: &HashSet<VolumeId>,
) -> HashMap<VolumeId, VolumeMatch> {
    let known: HashSet<String> = stored
        .iter()
        .map(|v| v.volume_guid.to_ascii_lowercase())
        .collect();
    let mut found = HashMap::new();
    let mut unmatched_local = Vec::new();
    for volume in stored {
        match key_kind(&volume.volume_guid) {
            VolumeKind::Network => {
                if !shares_for.contains(&volume.id) {
                    continue;
                }
                if let Some(info) = provider.share(&volume.volume_guid) {
                    found.insert(
                        volume.id,
                        VolumeMatch {
                            info,
                            by_serial: false,
                        },
                    );
                }
            }
            VolumeKind::Local => {
                match mounted
                    .iter()
                    .find(|m| m.key.eq_ignore_ascii_case(&volume.volume_guid))
                {
                    Some(info) => {
                        found.insert(
                            volume.id,
                            VolumeMatch {
                                info: info.clone(),
                                by_serial: false,
                            },
                        );
                    }
                    None => unmatched_local.push(volume),
                }
            }
        }
    }

    // Serial fallback: candidate pairs (stored volume, mounted volume with an unknown key).
    let same = |volume: &Volume, info: &VolumeInfo| {
        info.kind == VolumeKind::Local
            && !known.contains(&info.key.to_ascii_lowercase())
            && usable_serial(volume.serial.as_deref()).is_some_and(|serial| {
                usable_serial(info.serial.as_deref())
                    .is_some_and(|s| s.eq_ignore_ascii_case(serial))
            })
            && volume.label.trim().to_lowercase() == info.label.trim().to_lowercase()
    };
    for volume in &unmatched_local {
        let mut candidates = mounted.iter().filter(|info| same(volume, info));
        let (Some(info), None) = (candidates.next(), candidates.next()) else {
            continue;
        };
        let claimants = unmatched_local.iter().filter(|v| same(v, info)).count();
        if claimants == 1 {
            found.insert(
                volume.id,
                VolumeMatch {
                    info: info.clone(),
                    by_serial: true,
                },
            );
        }
    }
    found
}

/// Current state of every root, e.g. at startup before the [`super::RootWatcher`]'s first poll
/// (which is a baseline and reports nothing).
///
/// **Blocking:** like [`RootsSnapshot::resolve`], up to the SMB timeout per unreachable share that
/// holds a root.
pub fn root_statuses(store: &Store, provider: &dyn VolumeProvider) -> Result<Vec<RootStatus>> {
    RootsSnapshot::load(store)?.resolve(provider)
}

/// Current state of one root (e.g. right before pruning it: pass
/// `status.state.availability()` to [`Store::prune_unseen`]). `None` if the root does not exist.
///
/// **Blocking:** only this root's volume is resolved; a local root does no network I/O, a root on
/// a share can block for the SMB timeout when the server is gone.
pub fn root_status(
    store: &Store,
    provider: &dyn VolumeProvider,
    root_id: RootId,
) -> Result<Option<RootStatus>> {
    let mut snapshot = RootsSnapshot::load(store)?;
    snapshot.roots.retain(|root| root.id == root_id);
    Ok(snapshot.resolve(provider)?.into_iter().next())
}

/// Refresh label, serial and last-seen time of every stored volume that is online under its own
/// key, and list the stored volumes that only look like a mounted volume (serial + label) as
/// proposals. **Nothing is rebound here** (a cloned disk has the same serial and label): ask the
/// user and call [`confirm_rebind`]. Call at startup and when a root comes online.
///
/// **Blocking:** asks the provider for each network share that holds a root (up to the SMB timeout
/// per unreachable share). Call it off the UI thread.
pub fn refresh_volumes(
    store: &Store,
    provider: &dyn VolumeProvider,
    now: i64,
) -> Result<VolumeRefresh> {
    let snapshot = RootsSnapshot::load(store)?;
    let mounted = provider.mounted()?;
    let shares_for: HashSet<VolumeId> = snapshot.roots.iter().map(|r| r.volume_id).collect();
    let matches = match_volumes(&snapshot.volumes, &mounted, provider, &shares_for);
    let mut refresh = VolumeRefresh::default();
    for (id, m) in &matches {
        if m.by_serial {
            refresh.proposed.push(PendingRebind::new(*id, &m.info));
        } else {
            refresh.online.push(*id);
        }
    }
    refresh.online.sort();
    refresh.proposed.sort_by_key(|p| p.volume_id);
    store.atomic(|s| {
        for id in &refresh.online {
            if let Some(VolumeMatch { info, .. }) = matches.get(id) {
                s.upsert_volume(&info.key, info.serial.as_deref(), &info.label, now)?;
            }
        }
        Ok(())
    })?;
    Ok(refresh)
}

/// The user confirmed that the mounted volume `key` is the stored volume `volume_id` (whose GUID
/// changed): rebind it, keeping its id and so all its roots, tracks and stars. From then on its
/// roots resolve as [`RootState::Online`] and may be pruned.
///
/// Refused with [`VolumeError::RebindRefused`] when `key` is not a mounted local volume or when
/// the stored volume is itself mounted under its own key; fails with a store error when `key`
/// already belongs to another stored volume. Does no network I/O.
pub fn confirm_rebind(
    store: &Store,
    provider: &dyn VolumeProvider,
    volume_id: VolumeId,
    key: &str,
    now: i64,
) -> Result<()> {
    let refused = |reason: &str| VolumeError::RebindRefused(reason.to_owned());
    let stored = store
        .list_volumes()?
        .into_iter()
        .find(|v| v.id == volume_id)
        .ok_or(VolumeError::Store(StoreError::NotFound("volume")))?;
    let mounted = provider.mounted()?;
    if mounted
        .iter()
        .any(|m| m.key.eq_ignore_ascii_case(&stored.volume_guid))
    {
        return Err(refused("the stored volume is connected under its own id"));
    }
    let info = mounted
        .iter()
        .find(|m| m.kind == VolumeKind::Local && m.key.eq_ignore_ascii_case(key))
        .ok_or_else(|| refused("that volume is not connected"))?;
    store.rebind_volume(
        volume_id,
        &info.key,
        info.serial.as_deref(),
        &info.label,
        now,
    )?;
    Ok(())
}

/// [`add_root_with`] with [`SerialMatch::Propose`]: a look-alike volume is proposed for a rebind,
/// never rebound.
///
/// **Blocking:** see [`add_root_with`].
pub fn add_root(
    store: &Store,
    provider: &dyn VolumeProvider,
    path: &Path,
    now: i64,
) -> Result<RootAdded> {
    add_root_with(store, provider, path, now, SerialMatch::Propose)
}

/// The stored roots that adding `path` would absorb (the roots strictly below it on the same volume), so a caller can
/// take them out of the scan queue *before* [`add_root_with`] merges them. Empty when `path` is on a volume the library
/// does not know yet, is itself a root, or is covered by one.
///
/// **Blocking:** see [`add_root_with`] (the path is located).
pub fn roots_absorbed_by(
    store: &Store,
    provider: &dyn VolumeProvider,
    path: &Path,
) -> Result<Vec<RootId>> {
    let LocatedPath { volume, rel_path } = provider.locate(path)?;
    let Some(known) = store
        .list_volumes()?
        .into_iter()
        .find(|v| v.volume_guid.eq_ignore_ascii_case(&volume.key))
    else {
        return Ok(Vec::new());
    };
    Ok(store
        .list_roots()?
        .into_iter()
        .filter(|r| r.volume_id == known.id && relpath::is_strictly_within(&rel_path, &r.rel_path))
        .map(|r| r.id)
        .collect())
}

/// Add `path` as a library root (PLAN section 4, Roots):
/// * the same folder again, however it is reached, is a no-op ([`RootAdded::AlreadyAdded`]);
/// * a folder inside an existing root is rejected with [`VolumeError::Covered`] ("already
///   covered by E:\Music", using the covering root's current path);
/// * a parent of existing roots absorbs them, keeping their tracks and embeddings;
/// * a folder on an unknown volume with the serial and label of a stored, unmounted volume gives
///   [`RootAdded::RebindProposed`] ([`SerialMatch::Propose`]) or is registered as a new volume
///   ([`SerialMatch::NewVolume`]); it is never rebound silently.
///
/// `path` must be an existing, readable folder. The volume is registered (or refreshed) in the
/// same transaction as the root. The stored display path is the folder's resolved path at add
/// time (through its volume's drive letter or share, not a subst or mapped drive letter).
///
/// **Blocking:** a path on a network share is opened (SMB I/O, up to the timeout when the server
/// is gone); no other share is contacted.
pub fn add_root_with(
    store: &Store,
    provider: &dyn VolumeProvider,
    path: &Path,
    now: i64,
    serial_match: SerialMatch,
) -> Result<RootAdded> {
    match provider.dir_state(path) {
        DirState::Present => {}
        DirState::Absent => return Err(VolumeError::NotAFolder(path.to_path_buf())),
        DirState::Unreadable(reason) => {
            return Err(VolumeError::Unreadable {
                path: path.to_path_buf(),
                reason,
            });
        }
    }
    let LocatedPath { volume, rel_path } = provider.locate(path)?;
    let base = volume.base_path();
    let resolved = join_rel(&base, &rel_path);
    let stored = store.list_volumes()?;
    let known = stored
        .iter()
        .any(|v| v.volume_guid.eq_ignore_ascii_case(&volume.key));
    if !known && volume.kind == VolumeKind::Local && serial_match == SerialMatch::Propose {
        let mounted = provider.mounted()?;
        // No share ids: only local volumes take part, so no network I/O.
        let proposal = match_volumes(&stored, &mounted, provider, &HashSet::new())
            .into_iter()
            .find(|(_, m)| m.by_serial && m.info.key.eq_ignore_ascii_case(&volume.key));
        if let Some((id, m)) = proposal {
            return Ok(RootAdded::RebindProposed {
                rebind: PendingRebind::new(id, &m.info),
                path: resolved,
            });
        }
    }
    let display = resolved.to_string_lossy().into_owned();

    let outcome = store.atomic(|s| {
        let volume_id =
            s.upsert_volume(&volume.key, volume.serial.as_deref(), &volume.label, now)?;
        let on_volume: Vec<Root> = s
            .list_roots()?
            .into_iter()
            .filter(|root| root.volume_id == volume_id)
            .collect();
        if let Some(same) = on_volume.iter().find(|root| {
            relpath::is_within(&root.rel_path, &rel_path)
                && relpath::is_within(&rel_path, &root.rel_path)
        }) {
            return Ok(RootAdded::AlreadyAdded {
                root_id: same.id,
                path: join_rel(&base, &same.rel_path),
            });
        }
        if let Some(cover) = on_volume
            .iter()
            .find(|root| relpath::is_within(&root.rel_path, &rel_path))
        {
            return Err(StoreError::RootCovered {
                existing: join_rel(&base, &cover.rel_path)
                    .to_string_lossy()
                    .into_owned(),
            });
        }
        let added = s.add_root(volume_id, &rel_path, &display, now)?;
        Ok(RootAdded::Added {
            root_id: added.root_id,
            absorbed: added.absorbed,
            path: resolved.clone(),
        })
    });
    match outcome {
        Ok(added) => Ok(added),
        Err(StoreError::RootCovered { existing }) => Err(VolumeError::Covered { existing }),
        Err(other) => Err(other.into()),
    }
}
