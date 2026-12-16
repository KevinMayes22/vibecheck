//! Library roots on top of volume identity: add (with nesting rules), resolve to a current path or
//! a typed offline/missing state, and refresh stored volume identity.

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

/// A root with its current state.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RootStatus {
    /// The stored root.
    pub root: Root,
    /// Name to show for the volume ("Connect {volume_label} to play"): the label, or the drive /
    /// share it was added from when the label is empty.
    pub volume_label: String,
    /// Current state.
    pub state: RootState,
}

/// Outcome of [`add_root`].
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
}

/// How a stored volume was found among the online ones.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VolumeMatch {
    /// The online volume.
    pub info: VolumeInfo,
    /// Found by serial + label because its key changed; the store should be rebound
    /// ([`refresh_volumes`] does it).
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
    pub fn resolve(&self, provider: &dyn VolumeProvider) -> Result<Vec<RootStatus>> {
        let mounted = provider.mounted()?;
        let matches = match_volumes(&self.volumes, &mounted, provider);
        let volumes: HashMap<VolumeId, &Volume> = self.volumes.iter().map(|v| (v.id, v)).collect();
        Ok(self
            .roots
            .iter()
            .map(|root| {
                let found = matches.get(&root.volume_id).map(|m| &m.info);
                let state = match found {
                    None => RootState::Offline,
                    Some(info) => {
                        let path = join_rel(&info.base_path(), &root.rel_path);
                        match provider.dir_state(&path) {
                            DirState::Present => RootState::Online { path },
                            DirState::Absent => RootState::Missing { path },
                            DirState::Unreadable(error) => RootState::Unreadable { path, error },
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
    // `E:\Music` -> `E:`; `\\nas\media\Music` -> `\\nas\media`.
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
/// serial + label match (both ways unique, and only to a volume whose key is not known yet);
/// network shares by asking the provider once per share.
pub fn match_volumes(
    stored: &[Volume],
    mounted: &[VolumeInfo],
    provider: &dyn VolumeProvider,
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

/// Current state of every root.
pub fn root_statuses(store: &Store, provider: &dyn VolumeProvider) -> Result<Vec<RootStatus>> {
    RootsSnapshot::load(store)?.resolve(provider)
}

/// Current state of one root (e.g. right before pruning it: pass
/// `status.state.availability()` to [`Store::prune_unseen`]). `None` if the root does not exist.
pub fn root_status(
    store: &Store,
    provider: &dyn VolumeProvider,
    root_id: RootId,
) -> Result<Option<RootStatus>> {
    let mut snapshot = RootsSnapshot::load(store)?;
    snapshot.roots.retain(|root| root.id == root_id);
    Ok(snapshot.resolve(provider)?.into_iter().next())
}

/// Refresh label, serial and last-seen time of every stored volume that is online, and rebind a
/// volume recognised by serial + label to its new key. Returns the online volume ids. Call at
/// startup and when a root comes online.
pub fn refresh_volumes(
    store: &Store,
    provider: &dyn VolumeProvider,
    now: i64,
) -> Result<Vec<VolumeId>> {
    let stored = store.list_volumes()?;
    let mounted = provider.mounted()?;
    let matches = match_volumes(&stored, &mounted, provider);
    let mut ids: Vec<VolumeId> = matches.keys().copied().collect();
    ids.sort();
    store.atomic(|s| {
        for id in &ids {
            let Some(m) = matches.get(id) else { continue };
            let info = &m.info;
            if m.by_serial {
                s.rebind_volume(*id, &info.key, info.serial.as_deref(), &info.label, now)?;
            } else {
                s.upsert_volume(&info.key, info.serial.as_deref(), &info.label, now)?;
            }
        }
        Ok(())
    })?;
    Ok(ids)
}

/// Add `path` as a library root (PLAN section 4, Roots):
/// * the same folder again, however it is reached, is a no-op ([`RootAdded::AlreadyAdded`]);
/// * a folder inside an existing root is rejected with [`VolumeError::Covered`] ("already
///   covered by E:\Music", using the covering root's current path);
/// * a parent of existing roots absorbs them, keeping their tracks and embeddings.
///
/// `path` must be an existing, readable folder. The volume is registered (or refreshed, or
/// rebound when recognised by serial + label) in the same transaction.
pub fn add_root(
    store: &Store,
    provider: &dyn VolumeProvider,
    path: &Path,
    now: i64,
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
    let stored = store.list_volumes()?;
    let rebind = if stored
        .iter()
        .any(|v| v.volume_guid.eq_ignore_ascii_case(&volume.key))
    {
        None
    } else {
        let mounted = provider.mounted()?;
        match_volumes(&stored, &mounted, provider)
            .into_iter()
            .find(|(_, m)| m.by_serial && m.info.key.eq_ignore_ascii_case(&volume.key))
            .map(|(id, _)| id)
    };
    let base = volume.base_path();
    let display = path.to_string_lossy().into_owned();

    let outcome = store.atomic(|s| {
        let volume_id = match rebind {
            Some(id) => {
                s.rebind_volume(
                    id,
                    &volume.key,
                    volume.serial.as_deref(),
                    &volume.label,
                    now,
                )?;
                id
            }
            None => s.upsert_volume(&volume.key, volume.serial.as_deref(), &volume.label, now)?,
        };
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
            path: join_rel(&base, &rel_path),
        })
    });
    match outcome {
        Ok(added) => Ok(added),
        Err(StoreError::RootCovered { existing }) => Err(VolumeError::Covered { existing }),
        Err(other) => Err(other.into()),
    }
}
