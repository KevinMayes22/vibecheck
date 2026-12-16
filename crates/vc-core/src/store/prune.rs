//! Scan-time pruning with a safety interlock: rows are removed only when the caller states that the
//! root is fully available.

use std::fmt;

use rusqlite::params;

use super::content::GcReport;
use super::{Generation, Result, RootId, Store, StoreError};

/// What the caller knows about a root right now (PLAN section 4, Pruning).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RootAvailability {
    /// The volume is online and the root folder exists: pruning is allowed.
    Available,
    /// The volume is offline: its rows must be kept.
    VolumeOffline,
    /// The volume is online but the root folder is gone: ask the user before deleting anything.
    RootMissing,
}

impl fmt::Display for RootAvailability {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Available => f.write_str("root is available"),
            Self::VolumeOffline => f.write_str("volume is offline; its tracks are kept"),
            Self::RootMissing => {
                f.write_str("root folder is missing on an online volume; ask the user first")
            }
        }
    }
}

/// What [`Store::prune_unseen`] removed.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct PruneReport {
    /// Locations removed because the scan did not see them.
    pub locations_removed: usize,
    /// Containers (zips) removed because the scan did not see them.
    pub containers_removed: usize,
    /// Audio and groups garbage-collected as a consequence.
    pub gc: GcReport,
}

impl Store {
    /// Remove locations and containers of `root_id` that were not marked seen in generation `seen`
    /// or later, then garbage-collect orphaned audio.
    ///
    /// Call only after a scan of the root ran to completion (never after a cancel or failure) and
    /// every visited or skipped file/zip was marked seen. Refused unless `availability` is
    /// [`RootAvailability::Available`]; nothing is touched when refused.
    pub fn prune_unseen(
        &self,
        root_id: RootId,
        seen: Generation,
        availability: RootAvailability,
    ) -> Result<PruneReport> {
        if availability != RootAvailability::Available {
            return Err(StoreError::PruneRefused(availability));
        }
        self.atomic(|s| {
            let locations_removed = s.conn().execute(
                "DELETE FROM locations WHERE root_id = ?1 AND seen_gen < ?2",
                params![root_id, seen],
            )?;
            let containers_removed = s.conn().execute(
                "DELETE FROM containers WHERE root_id = ?1 AND seen_gen < ?2",
                params![root_id, seen],
            )?;
            let gc = s.gc_orphans()?;
            Ok(PruneReport {
                locations_removed,
                containers_removed,
                gc,
            })
        })
    }
}
