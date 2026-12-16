//! Scan-time pruning with a safety interlock: rows are removed only when the caller states that the
//! root is fully available.

use std::fmt;

use rusqlite::{OptionalExtension, params};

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
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PruneReport {
    /// Locations removed because the scan did not see them.
    pub locations_removed: usize,
    /// Containers (zips) removed because the scan did not see them.
    pub containers_removed: usize,
    /// Audio and groups garbage-collected as a consequence (with their ids, so the in-memory
    /// vector matrix can be updated).
    pub gc: GcReport,
}

impl Store {
    /// Record that the scan of `root_id` under generation `seen` walked the whole root. Only a
    /// finished generation can be pruned; call it last, never after a cancel or fatal error.
    pub fn finish_root_scan(&self, root_id: RootId, seen: Generation) -> Result<()> {
        let n = self.conn().execute(
            "UPDATE roots SET completed_gen = ?2 WHERE id = ?1",
            params![root_id, seen],
        )?;
        if n == 0 {
            return Err(StoreError::NotFound("root"));
        }
        Ok(())
    }

    /// Remove locations and containers of `root_id` that were not marked seen in generation `seen`
    /// or later, then garbage-collect orphaned audio.
    ///
    /// `seen` must be the generation recorded by [`Store::finish_root_scan`] for this root (the
    /// last completed scan); any other generation is refused with [`StoreError::Invalid`], so a
    /// cancelled or failed scan can never prune. Every visited or skipped file/zip must have been
    /// marked seen (see the scan contract in the module docs). Refused unless `availability` is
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
            let completed: Option<Generation> = s
                .conn()
                .query_row(
                    "SELECT completed_gen FROM roots WHERE id = ?1",
                    params![root_id],
                    |row| row.get(0),
                )
                .optional()?
                .ok_or(StoreError::NotFound("root"))?;
            if completed != Some(seen) {
                return Err(StoreError::Invalid(format!(
                    "generation {} of root {} was not completed (last completed: {:?});                      refusing to prune",
                    seen.0,
                    root_id.0,
                    completed.map(|g| g.0)
                )));
            }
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
