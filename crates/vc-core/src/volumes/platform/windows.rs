//! Windows volume identity via the Win32 volume management API (`windows` crate).
//!
//! * [`SystemVolumes::locate`] opens the path (no access rights requested, so locked or
//!   read-protected folders still work and nothing is ever written) and asks
//!   `GetFinalPathNameByHandleW` for its canonical name with the volume GUID
//!   (`\\?\Volume{...}\rel`). That resolves subst drives, junctions, symlinks and folder mount
//!   points. Network files have no GUID; for them the DOS name `\\?\UNC\server\share\rel` gives
//!   the share (mapped drives included).
//! * [`SystemVolumes::mounted`] enumerates volumes with `FindFirstVolumeW` / `FindNextVolumeW`;
//!   a volume whose `GetVolumeInformationW` fails (empty card reader, no media) is not mounted.
//! * Mount points come from `GetVolumePathNamesForVolumeNameW`, drive letters first.

use std::ffi::OsStr;
use std::fs::{File, OpenOptions};
use std::io;
use std::os::windows::ffi::OsStrExt;
use std::os::windows::fs::OpenOptionsExt;
use std::os::windows::io::AsRawHandle;
use std::path::{Path, PathBuf};

use ::windows::Win32::Foundation::{ERROR_NO_MORE_FILES, HANDLE};
use ::windows::Win32::Storage::FileSystem::{
    FILE_FLAG_BACKUP_SEMANTICS, FindFirstVolumeW, FindNextVolumeW, FindVolumeClose,
    GETFINALPATHNAMEBYHANDLE_FLAGS, GetFinalPathNameByHandleW, GetVolumeInformationW,
    GetVolumePathNamesForVolumeNameW, VOLUME_NAME_DOS, VOLUME_NAME_GUID,
};
use ::windows::Win32::System::Diagnostics::Debug::{SEM_FAILCRITICALERRORS, SetThreadErrorMode};
use ::windows::core::PCWSTR;

use crate::volumes::{
    DirState, LocatedPath, Result, VolumeError, VolumeInfo, VolumeKind, VolumeProvider,
    dir_state_of, key_kind, key_path, split_final_path,
};

/// Longest path Windows hands out (UNICODE_STRING limit), in UTF-16 units.
const MAX_WIDE: usize = 32_768;

/// The real machine's volumes.
#[derive(Debug, Default, Clone, Copy)]
pub struct SystemVolumes;

/// NUL-terminated UTF-16 copy of `s`.
fn wide(s: &OsStr) -> Vec<u16> {
    s.encode_wide().chain(std::iter::once(0)).collect()
}

/// The UTF-16 units of `buf` up to its first NUL, as a `String` (lossy for unpaired surrogates).
fn from_wide(buf: &[u16]) -> String {
    let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    String::from_utf16_lossy(&buf[..end])
}

fn final_path(file: &File, flags: GETFINALPATHNAMEBYHANDLE_FLAGS) -> io::Result<String> {
    let handle = HANDLE(file.as_raw_handle());
    let mut buf = vec![0u16; 512];
    // The required size is reported once; a few rounds cover a path renamed in between.
    for _ in 0..4 {
        // SAFETY: `handle` is an open handle owned by `file`, which outlives this call; `buf` is a
        // valid, writable slice and the function writes at most `buf.len()` units into it.
        let n = unsafe { GetFinalPathNameByHandleW(handle, &mut buf, flags) } as usize;
        if n == 0 {
            return Err(io::Error::last_os_error());
        }
        if n < buf.len() {
            // Success: `n` excludes the terminating NUL. Reject unpaired surrogates rather than
            // storing a path that cannot be opened again.
            return String::from_utf16(&buf[..n])
                .map_err(|_| io::Error::new(io::ErrorKind::InvalidData, "path is not Unicode"));
        }
        // Too small: `n` is the required size including the NUL.
        if n > MAX_WIDE {
            return Err(io::Error::new(io::ErrorKind::InvalidData, "path too long"));
        }
        buf.resize(n, 0);
    }
    Err(io::Error::new(
        io::ErrorKind::InvalidData,
        "path length kept changing",
    ))
}

/// Make the calling thread fail critical errors (no disk in the drive, drive not ready) instead
/// of showing a system dialog. Lasts for the thread's lifetime.
pub fn suppress_error_dialogs() {
    // SAFETY: takes plain flags; passing no old-mode pointer is allowed. Only the calling
    // thread's error mode changes.
    let _ = unsafe { SetThreadErrorMode(SEM_FAILCRITICALERRORS, None) };
}

/// Label and serial of the volume whose top directory is `root` (with trailing backslash).
/// `None` when the volume is not ready (no media) or unreachable.
fn label_and_serial(root: &Path) -> Option<(String, Option<String>)> {
    let root = wide(root.as_os_str());
    let mut label = [0u16; 261];
    let mut serial = 0u32;
    // SAFETY: `root` is NUL-terminated and lives across the call; `label` is a valid writable
    // buffer whose length is passed with it; `serial` points to a live local.
    unsafe {
        GetVolumeInformationW(
            PCWSTR(root.as_ptr()),
            Some(&mut label),
            Some(&mut serial),
            None,
            None,
            None,
        )
    }
    .ok()?;
    let serial = (serial != 0).then(|| format!("{:04X}-{:04X}", serial >> 16, serial & 0xFFFF));
    Some((from_wide(&label), serial))
}

/// Mount points of a volume (`\\?\Volume{...}\`), drive letters first.
fn mount_points(key: &str) -> Vec<PathBuf> {
    let name = wide(OsStr::new(key));
    let mut buf = vec![0u16; 256];
    for _ in 0..4 {
        let mut needed = 0u32;
        // SAFETY: `name` is NUL-terminated and lives across the call; `buf` is a valid writable
        // buffer whose length is passed with it; `needed` points to a live local.
        let result = unsafe {
            GetVolumePathNamesForVolumeNameW(PCWSTR(name.as_ptr()), Some(&mut buf), &mut needed)
        };
        match result {
            Ok(()) => {
                let mut points: Vec<PathBuf> = buf
                    .split(|&c| c == 0)
                    .take_while(|s| !s.is_empty())
                    .map(|s| PathBuf::from(String::from_utf16_lossy(s)))
                    .collect();
                // `X:\` first, then folder mount points, shortest first.
                points.sort_by_key(|p| p.as_os_str().len());
                return points;
            }
            Err(_) if (needed as usize) > buf.len() && (needed as usize) <= MAX_WIDE => {
                buf.resize(needed as usize, 0);
            }
            Err(_) => return Vec::new(),
        }
    }
    Vec::new()
}

/// Full info for a key, or `None` when the volume or share is not available now.
fn info_for(key: &str) -> Option<VolumeInfo> {
    let kind = key_kind(key);
    let top = key_path(key);
    let (label, serial) = label_and_serial(&top)?;
    let mount_points = match kind {
        VolumeKind::Local => mount_points(key),
        VolumeKind::Network => vec![top],
    };
    Some(VolumeInfo {
        key: key.to_owned(),
        serial,
        label,
        kind,
        mount_points,
    })
}

/// Closes a `FindFirstVolumeW` search handle on drop.
struct VolumeSearch(HANDLE);

impl Drop for VolumeSearch {
    fn drop(&mut self) {
        // SAFETY: the handle came from a successful `FindFirstVolumeW` and is closed only here.
        let _ = unsafe { FindVolumeClose(self.0) };
    }
}

impl VolumeProvider for SystemVolumes {
    fn locate(&self, path: &Path) -> Result<LocatedPath> {
        let io_err = |source| VolumeError::Io {
            path: path.to_path_buf(),
            source,
        };
        // No access rights: enough to query the name, works on folders we may not read, and can
        // never modify anything. BACKUP_SEMANTICS is required to open a directory.
        let file = OpenOptions::new()
            .access_mode(0)
            .custom_flags(FILE_FLAG_BACKUP_SEMANTICS.0)
            .open(path)
            .map_err(io_err)?;
        let canonical = match final_path(&file, VOLUME_NAME_GUID) {
            Ok(name) => name,
            Err(_) => final_path(&file, VOLUME_NAME_DOS).map_err(io_err)?,
        };
        let unidentified = |reason: &str| VolumeError::Unidentified {
            path: path.to_path_buf(),
            reason: reason.to_owned(),
        };
        let (key, rel_path) = split_final_path(&canonical)
            .ok_or_else(|| unidentified("the drive has no volume GUID and is not a share"))?;
        let volume = match info_for(&key) {
            Some(info) => info,
            // A local volume we just opened a file on is there even if it hides its label.
            None if key_kind(&key) == VolumeKind::Local => VolumeInfo {
                mount_points: mount_points(&key),
                key,
                serial: None,
                label: String::new(),
                kind: VolumeKind::Local,
            },
            None => return Err(unidentified("the network share does not answer")),
        };
        Ok(LocatedPath { volume, rel_path })
    }

    fn mounted(&self) -> Result<Vec<VolumeInfo>> {
        let mut name = vec![0u16; 64];
        // SAFETY: `name` is a valid writable buffer whose length is passed with it.
        let handle = unsafe { FindFirstVolumeW(&mut name) }
            .map_err(|err| VolumeError::Enumerate(io::Error::from(err)))?;
        let search = VolumeSearch(handle);
        let mut keys = Vec::new();
        loop {
            keys.push(from_wide(&name));
            name.fill(0);
            // SAFETY: `search.0` is a live search handle (closed only by `search`'s drop, after
            // this loop); `name` is a valid writable buffer whose length is passed with it.
            match unsafe { FindNextVolumeW(search.0, &mut name) } {
                Ok(()) => {}
                Err(err) if err.code() == ERROR_NO_MORE_FILES.to_hresult() => break,
                // A partial list would report roots offline: fail the whole poll instead.
                Err(err) => return Err(VolumeError::Enumerate(io::Error::from(err))),
            }
        }
        drop(search);
        Ok(keys
            .iter()
            .filter_map(|guid_path| split_final_path(guid_path))
            .filter_map(|(key, _)| info_for(&key))
            .collect())
    }

    fn share(&self, key: &str) -> Option<VolumeInfo> {
        (key_kind(key) == VolumeKind::Network)
            .then(|| info_for(key))
            .flatten()
    }

    fn dir_state(&self, path: &Path) -> DirState {
        dir_state_of(path)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::volumes::join_rel;

    fn same_dir(a: &Path, b: &Path) -> bool {
        std::fs::canonicalize(a).unwrap() == std::fs::canonicalize(b).unwrap()
    }

    #[test]
    fn locates_a_temp_dir_and_resolves_it_back() {
        let dir = tempfile::tempdir().unwrap();
        let sys = SystemVolumes;
        let located = sys.locate(dir.path()).unwrap();
        assert!(
            located.volume.key.starts_with(r"\\?\Volume{"),
            "{located:?}"
        );
        assert_eq!(located.volume.kind, VolumeKind::Local);
        assert!(!located.rel_path.is_empty());
        assert!(!located.rel_path.contains('\\'));

        let mounted = sys.mounted().unwrap();
        let online = mounted
            .iter()
            .find(|v| v.key == located.volume.key)
            .expect("the temp dir's volume is mounted");
        let back = join_rel(&online.base_path(), &located.rel_path);
        assert!(same_dir(&back, dir.path()), "{back:?} vs {:?}", dir.path());
        assert_eq!(sys.dir_state(&back), DirState::Present);
    }

    #[test]
    fn the_volume_guid_path_itself_reaches_files() {
        let dir = tempfile::tempdir().unwrap();
        let located = SystemVolumes.locate(dir.path()).unwrap();
        let via_guid = join_rel(&key_path(&located.volume.key), &located.rel_path);
        assert_eq!(SystemVolumes.dir_state(&via_guid), DirState::Present);
    }

    #[test]
    fn locates_long_paths() {
        let dir = tempfile::tempdir().unwrap();
        let mut long = dir.path().to_path_buf();
        for i in 0..12 {
            long.push(format!("a-fairly-long-folder-name-number-{i:02}"));
        }
        assert!(long.as_os_str().len() > 300);
        std::fs::create_dir_all(&long).unwrap();
        let located = SystemVolumes.locate(&long).unwrap();
        assert!(
            located
                .rel_path
                .ends_with("a-fairly-long-folder-name-number-11")
        );
        let back = join_rel(&located.volume.base_path(), &located.rel_path);
        assert_eq!(SystemVolumes.dir_state(&back), DirState::Present);
    }

    #[test]
    fn a_missing_path_is_an_io_error_and_absent() {
        let dir = tempfile::tempdir().unwrap();
        let gone = dir.path().join("not-here");
        assert!(matches!(
            SystemVolumes.locate(&gone),
            Err(VolumeError::Io { .. })
        ));
        assert_eq!(SystemVolumes.dir_state(&gone), DirState::Absent);
        let file = dir.path().join("file.txt");
        std::fs::write(&file, b"x").unwrap();
        assert_eq!(SystemVolumes.dir_state(&file), DirState::Absent);
    }

    /// Manual probe: `VC_PROBE_PATH=E:\ cargo test -p vc-core probe_real_path -- --ignored
    /// --nocapture` prints what the provider sees (read-only).
    #[test]
    #[ignore = "manual probe of a real drive"]
    fn probe_real_path() {
        let path = std::env::var("VC_PROBE_PATH").unwrap_or_else(|_| r"C:\".into());
        let located = SystemVolumes.locate(Path::new(&path));
        println!("locate({path}) = {located:#?}");
        for volume in SystemVolumes.mounted().unwrap() {
            println!("mounted: {volume:?}");
        }
    }
}
