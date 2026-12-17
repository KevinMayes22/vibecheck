//! Housekeeping of `dragout\`: the stable copies of zip entries handed to a DAW by drag-out
//! (`dragout\<audio id>\<file>`). They are kept so a DAW project keeps working for a while, but not forever.

use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use super::Core;

/// Copies not dragged for this long are deleted.
pub(crate) const MAX_AGE: Duration = Duration::from_secs(30 * 24 * 3600);
/// Total size above which the oldest copies are deleted: 2 GiB.
pub(crate) const MAX_BYTES: u64 = 2 << 30;

/// What a pruning pass did.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct Pruned {
    pub removed: usize,
    pub freed: u64,
    pub remaining: u64,
}

struct Copy {
    path: PathBuf,
    size: u64,
    modified: SystemTime,
}

/// Deletes copies in `dir` older than `max_age` (as of `now`), then the oldest ones until the total is at most
/// `max_bytes`. `protect` (the file being dragged) is never deleted. Emptied per-audio folders are removed too. Best
/// effort: a file that cannot be deleted (a DAW has it open) stays and still counts.
pub(crate) fn prune(
    dir: &Path,
    protect: Option<&Path>,
    now: SystemTime,
    max_age: Duration,
    max_bytes: u64,
) -> Pruned {
    let mut copies = Vec::new();
    let mut folders = Vec::new();
    for folder in fs::read_dir(dir).into_iter().flatten().flatten() {
        let folder = folder.path();
        if !folder.is_dir() {
            continue;
        }
        for file in fs::read_dir(&folder).into_iter().flatten().flatten() {
            let Ok(meta) = file.metadata() else { continue };
            if meta.is_file() {
                copies.push(Copy {
                    path: file.path(),
                    size: meta.len(),
                    modified: meta.modified().unwrap_or(now),
                });
            }
        }
        folders.push(folder);
    }
    let protected = |c: &Copy| protect.is_some_and(|p| same_file(p, &c.path));
    // Oldest first.
    copies.sort_by_key(|c| c.modified);
    let mut total: u64 = copies.iter().map(|c| c.size).sum();
    let mut out = Pruned::default();
    for copy in &copies {
        let too_old = now
            .duration_since(copy.modified)
            .is_ok_and(|age| age > max_age);
        if protected(copy) || !(too_old || total > max_bytes) {
            continue;
        }
        if fs::remove_file(&copy.path).is_ok() {
            total -= copy.size;
            out.removed += 1;
            out.freed += copy.size;
        }
    }
    for folder in folders {
        // Only succeeds on an empty folder.
        let _ = fs::remove_dir(&folder);
    }
    out.remaining = total;
    out
}

fn same_file(a: &Path, b: &Path) -> bool {
    a == b || matches!((fs::canonicalize(a), fs::canonicalize(b)), (Ok(a), Ok(b)) if a == b)
}

/// Marks `path` as just used, so pruning by age counts from the last drag, not from the first.
pub(crate) fn touch(path: &Path) {
    if let Ok(file) = fs::OpenOptions::new().write(true).open(path) {
        let _ = file.set_modified(SystemTime::now());
    }
}

impl Core {
    /// Prunes `dragout\` (see [`prune`]); `protect` is the copy about to be dragged.
    pub(crate) fn prune_dragout(&self, protect: Option<&Path>) -> Pruned {
        let pruned = prune(
            &self.paths.dragout(),
            protect,
            SystemTime::now(),
            MAX_AGE,
            MAX_BYTES,
        );
        if pruned.removed > 0 {
            tracing::info!(
                removed = pruned.removed,
                freed = pruned.freed,
                remaining = pruned.remaining,
                "pruned old drag-out copies"
            );
        }
        pruned
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const DAY: Duration = Duration::from_secs(24 * 3600);

    fn make(
        dir: &Path,
        audio: &str,
        name: &str,
        bytes: usize,
        age: Duration,
        now: SystemTime,
    ) -> PathBuf {
        let folder = dir.join(audio);
        fs::create_dir_all(&folder).unwrap();
        let path = folder.join(name);
        fs::write(&path, vec![1u8; bytes]).unwrap();
        let file = fs::OpenOptions::new().write(true).open(&path).unwrap();
        file.set_modified(now - age).unwrap();
        path
    }

    #[test]
    fn old_copies_go_and_recent_ones_stay() {
        let tmp = tempfile::tempdir().unwrap();
        let now = SystemTime::now();
        let old = make(tmp.path(), "1", "old.wav", 10, 40 * DAY, now);
        let fresh = make(tmp.path(), "2", "fresh.wav", 10, DAY, now);
        let out = prune(tmp.path(), None, now, 30 * DAY, u64::MAX);
        assert_eq!(
            out,
            Pruned {
                removed: 1,
                freed: 10,
                remaining: 10
            }
        );
        assert!(!old.exists() && fresh.exists());
        assert!(!tmp.path().join("1").exists(), "the emptied folder is gone");
        assert!(tmp.path().join("2").exists());
    }

    #[test]
    fn over_the_cap_the_oldest_go_first_and_the_protected_one_stays() {
        let tmp = tempfile::tempdir().unwrap();
        let now = SystemTime::now();
        let a = make(tmp.path(), "1", "a.wav", 100, 5 * DAY, now);
        let b = make(tmp.path(), "2", "b.wav", 100, 3 * DAY, now);
        let c = make(tmp.path(), "3", "c.wav", 100, DAY, now);
        // 300 bytes, cap 150: a and b would go, oldest first.
        let out = prune(tmp.path(), None, now, 30 * DAY, 150);
        assert_eq!((out.removed, out.remaining), (2, 100));
        assert!(!a.exists() && !b.exists() && c.exists());

        // The protected file is never removed, even when it is the oldest and the cap is exceeded.
        let d = make(tmp.path(), "4", "d.wav", 100, 9 * DAY, now);
        let out = prune(tmp.path(), Some(&d), now, 30 * DAY, 100);
        assert!(d.exists());
        assert!(!c.exists(), "the next oldest goes instead");
        assert_eq!(out.remaining, 100);

        // Even an expired protected file stays.
        let old = make(tmp.path(), "5", "old.wav", 10, 90 * DAY, now);
        prune(tmp.path(), Some(&old), now, 30 * DAY, u64::MAX);
        assert!(old.exists());
    }

    #[test]
    fn touching_makes_a_copy_young_again() {
        let tmp = tempfile::tempdir().unwrap();
        let now = SystemTime::now();
        let path = make(tmp.path(), "1", "a.wav", 10, 90 * DAY, now);
        touch(&path);
        prune(tmp.path(), None, SystemTime::now(), 30 * DAY, u64::MAX);
        assert!(path.exists());
    }

    #[test]
    fn a_missing_folder_is_fine() {
        let tmp = tempfile::tempdir().unwrap();
        let out = prune(&tmp.path().join("none"), None, SystemTime::now(), DAY, 0);
        assert_eq!(out, Pruned::default());
    }
}
