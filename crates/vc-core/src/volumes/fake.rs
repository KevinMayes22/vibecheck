//! In-memory [`VolumeProvider`] for tests: volumes that can be plugged in under any drive letter,
//! unplugged, re-keyed; folders per volume; subst / mapped drives; unreadable volumes.
//!
//! Paths are handled as strings (`\` or `/`, case-insensitive), so the fake behaves the same on
//! every OS.

use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard};

use super::{
    DirState, LocatedPath, Result, VolumeError, VolumeInfo, VolumeKind, VolumeProvider, key_path,
    local_key, network_key,
};
use crate::store::relpath;

#[derive(Debug)]
struct FakeVolume {
    info: VolumeInfo,
    online: bool,
    unreadable: bool,
    /// Folders (normalised volume-relative paths), ancestors included.
    dirs: Vec<String>,
}

#[derive(Debug, Default)]
struct FakeState {
    volumes: Vec<FakeVolume>,
    /// `(drive, target)`: `S:` maps to the target path (subst or mapped network drive).
    substs: Vec<(String, String)>,
}

/// Fake volume provider (see the module docs).
#[derive(Debug, Default)]
pub struct FakeVolumes {
    state: Mutex<FakeState>,
}

/// `E:\Music\` -> `E:/Music`; `\\nas\media` -> `nas/media`; `\\?\Volume{x}\a` -> `Volume{x}/a`.
fn norm(path: &str) -> String {
    let path = path.strip_prefix(r"\\?\").unwrap_or(path);
    path.split(['/', '\\'])
        .filter(|part| !part.is_empty() && *part != ".")
        .collect::<Vec<_>>()
        .join("/")
}

impl FakeVolumes {
    /// An empty machine.
    pub fn new() -> Self {
        Self::default()
    }

    fn lock(&self) -> MutexGuard<'_, FakeState> {
        self.state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    fn with_volume(&self, key: &str, f: impl FnOnce(&mut FakeVolume)) {
        let mut state = self.lock();
        if let Some(volume) = state
            .volumes
            .iter_mut()
            .find(|v| v.info.key.eq_ignore_ascii_case(key))
        {
            f(volume);
        }
    }

    /// Add an (unplugged) local volume; returns its key. `serial` may be empty.
    pub fn add_local(&self, guid: &str, serial: &str, label: &str) -> String {
        let key = local_key(guid);
        self.lock().volumes.push(FakeVolume {
            info: VolumeInfo {
                key: key.clone(),
                serial: (!serial.is_empty()).then(|| serial.to_owned()),
                label: label.to_owned(),
                kind: VolumeKind::Local,
                mount_points: Vec::new(),
            },
            online: false,
            unreadable: false,
            dirs: Vec::new(),
        });
        key
    }

    /// Add a reachable network share; returns its key (`\\server\share`).
    pub fn add_share(&self, server: &str, share: &str) -> String {
        let key = network_key(server, share);
        self.lock().volumes.push(FakeVolume {
            info: VolumeInfo {
                key: key.clone(),
                serial: None,
                label: share.to_owned(),
                kind: VolumeKind::Network,
                mount_points: vec![key_path(&key)],
            },
            online: true,
            unreadable: false,
            dirs: Vec::new(),
        });
        key
    }

    /// Plug a local volume in at these mount points (e.g. `["F:\\"]`), or reconnect a share.
    pub fn plug(&self, key: &str, mount_points: &[&str]) {
        self.with_volume(key, |v| {
            v.online = true;
            if v.info.kind == VolumeKind::Local {
                v.info.mount_points = mount_points.iter().map(PathBuf::from).collect();
            }
        });
    }

    /// Unplug a local volume or make a share unreachable.
    pub fn unplug(&self, key: &str) {
        self.with_volume(key, |v| {
            v.online = false;
            if v.info.kind == VolumeKind::Local {
                v.info.mount_points.clear();
            }
        });
    }

    /// Give a volume a new key (the OS re-assigned its GUID); serial and label stay.
    pub fn rekey(&self, key: &str, new_guid: &str) -> String {
        let new_key = local_key(new_guid);
        self.with_volume(key, |v| v.info.key = new_key.clone());
        new_key
    }

    /// Mark a volume's folders unreadable (access denied) or readable again.
    pub fn set_unreadable(&self, key: &str, unreadable: bool) {
        self.with_volume(key, |v| v.unreadable = unreadable);
    }

    /// Create a folder (and its ancestors) on a volume; `rel` is volume-relative.
    pub fn mkdir(&self, key: &str, rel: &str) {
        let rel = norm(rel);
        self.with_volume(key, |v| {
            let parts: Vec<&str> = rel.split('/').filter(|p| !p.is_empty()).collect();
            for n in 1..=parts.len() {
                let dir = parts[..n].join("/");
                if !v.dirs.iter().any(|d| eq_path(d, &dir)) {
                    v.dirs.push(dir);
                }
            }
        });
    }

    /// Delete a folder and everything below it.
    pub fn remove_dir(&self, key: &str, rel: &str) {
        let rel = norm(rel);
        self.with_volume(key, |v| {
            v.dirs.retain(|d| !relpath::is_within(&rel, d));
        });
    }

    /// Map a drive (`S:`) to a target path, like `subst S: E:\Music` or a mapped network drive.
    pub fn subst(&self, drive: &str, target: &str) {
        self.lock()
            .substs
            .push((norm(drive).to_ascii_lowercase(), target.to_owned()));
    }

    /// Resolve an absolute path to `(volume index, rel)` through substs and mount points.
    fn resolve(state: &FakeState, path: &Path) -> Option<(usize, String)> {
        let mut path = norm(&path.to_string_lossy());
        let first = path.split('/').next().unwrap_or("").to_ascii_lowercase();
        if let Some((_, target)) = state.substs.iter().find(|(drive, _)| *drive == first) {
            let rest = path.split_once('/').map_or("", |(_, rest)| rest);
            path = format!("{}/{rest}", norm(target));
        }
        let mut best: Option<(usize, usize, String)> = None;
        for (index, volume) in state.volumes.iter().enumerate() {
            if !volume.online {
                continue;
            }
            let mut bases: Vec<String> = volume
                .info
                .mount_points
                .iter()
                .map(|m| norm(&m.to_string_lossy()))
                .collect();
            bases.push(norm(&volume.info.key));
            for base in bases {
                if !relpath::is_within(&base, &path) {
                    continue;
                }
                let depth = base.split('/').count();
                if best.as_ref().is_none_or(|(_, d, _)| depth > *d) {
                    let rel = relpath::strip_parent(&base, &path).unwrap_or_default();
                    best = Some((index, depth, rel));
                }
            }
        }
        best.map(|(index, _, rel)| (index, rel))
    }
}

fn eq_path(a: &str, b: &str) -> bool {
    relpath::is_within(a, b) && relpath::is_within(b, a)
}

fn has_dir(volume: &FakeVolume, rel: &str) -> bool {
    rel.is_empty() || volume.dirs.iter().any(|d| eq_path(d, rel))
}

impl VolumeProvider for FakeVolumes {
    fn locate(&self, path: &Path) -> Result<LocatedPath> {
        let state = self.lock();
        let not_found = || VolumeError::Io {
            path: path.to_path_buf(),
            source: std::io::Error::from(std::io::ErrorKind::NotFound),
        };
        let (index, rel) = Self::resolve(&state, path).ok_or_else(not_found)?;
        let volume = &state.volumes[index];
        if volume.unreadable {
            return Err(VolumeError::Io {
                path: path.to_path_buf(),
                source: std::io::Error::from(std::io::ErrorKind::PermissionDenied),
            });
        }
        if !has_dir(volume, &rel) {
            return Err(not_found());
        }
        // The fake keeps original case in `dirs`; return the stored spelling.
        let rel = volume
            .dirs
            .iter()
            .find(|d| eq_path(d, &rel))
            .cloned()
            .unwrap_or(rel);
        Ok(LocatedPath {
            volume: volume.info.clone(),
            rel_path: rel,
        })
    }

    fn mounted(&self) -> Result<Vec<VolumeInfo>> {
        Ok(self
            .lock()
            .volumes
            .iter()
            .filter(|v| v.online && v.info.kind == VolumeKind::Local)
            .map(|v| v.info.clone())
            .collect())
    }

    fn share(&self, key: &str) -> Option<VolumeInfo> {
        self.lock()
            .volumes
            .iter()
            .find(|v| {
                v.online
                    && v.info.kind == VolumeKind::Network
                    && v.info.key.eq_ignore_ascii_case(key)
            })
            .map(|v| v.info.clone())
    }

    fn dir_state(&self, path: &Path) -> DirState {
        let state = self.lock();
        match Self::resolve(&state, path) {
            None => DirState::Absent,
            Some((index, rel)) => {
                let volume = &state.volumes[index];
                if volume.unreadable {
                    DirState::Unreadable("access denied".into())
                } else if has_dir(volume, &rel) {
                    DirState::Present
                } else {
                    DirState::Absent
                }
            }
        }
    }
}
