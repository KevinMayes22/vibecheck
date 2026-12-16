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
    /// A volume was found only by serial + label (its key changed, or it is a clone of the stored
    /// disk) and the user has not confirmed it yet: its rows must be kept.
    VolumeUnconfirmed,
}

impl fmt::Display for RootAvailability {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Available => f.write_str("root is available"),
            Self::VolumeOffline => f.write_str("volume is offline; its tracks are kept"),
            Self::RootMissing => {
                f.write_str("root folder is missing on an online volume; ask the user first")
            }
            Self::VolumeUnconfirmed => {
                f.write_str("volume recognised only by serial and label; confirm it first")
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
    /// A generation that [`Store::begin_generation`] has not handed out yet is refused.
    pub fn finish_root_scan(&self, root_id: RootId, seen: Generation) -> Result<()> {
        let current = self.current_generation()?;
        if seen.0 > current {
            return Err(StoreError::Invalid(format!(
                "generation {} has not been started (current: {current})",
                seen.0
            )));
        }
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
    /// or later, then garbage-collect the audio that lost a location this way, plus audio that
    /// this root's own earlier scans orphaned (generation `seen` or older). Audio orphaned by other
    /// roots is left alone, so a cancelled scan elsewhere cannot lose its content here.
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
                    "generation {} of root {} was not completed (last completed: {:?}); \
                     refusing to prune",
                    seen.0,
                    root_id.0,
                    completed.map(|g| g.0)
                )));
            }
            let mut lost = s.query_audio_ids(
                "SELECT DISTINCT audio_id FROM locations WHERE root_id = ?1 AND seen_gen < ?2",
                params![root_id, seen],
            )?;
            lost.extend(s.query_audio_ids(
                "WITH RECURSIVE doomed(id) AS (
                    SELECT id FROM containers WHERE root_id = ?1 AND seen_gen < ?2
                    UNION
                    SELECT c.id FROM containers c JOIN doomed d ON c.parent_container_id = d.id
                 )
                 SELECT DISTINCT audio_id FROM locations
                 WHERE container_id IN (SELECT id FROM doomed)",
                params![root_id, seen],
            )?);
            let locations_removed = s.conn().execute(
                "DELETE FROM locations WHERE root_id = ?1 AND seen_gen < ?2",
                params![root_id, seen],
            )?;
            let containers_removed = s.conn().execute(
                "DELETE FROM containers WHERE root_id = ?1 AND seen_gen < ?2",
                params![root_id, seen],
            )?;
            let gc = s.gc_audio_ids(&lost, Some((root_id, seen)))?;
            Ok(PruneReport {
                locations_removed,
                containers_removed,
                gc,
            })
        })
    }
}
