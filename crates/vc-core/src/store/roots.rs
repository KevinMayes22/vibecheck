//! Volumes and roots, including nesting rules (reject child, absorb children).

use rusqlite::{OptionalExtension, Row, params};

use super::content::GcReport;
use super::{Generation, Result, RootId, Store, StoreError, VolumeId, relpath};

/// A known volume (drive).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Volume {
    /// Row id.
    pub id: VolumeId,
    /// Windows volume GUID path (stable across drive-letter changes).
    pub volume_guid: String,
    /// Volume serial number, if known.
    pub serial: Option<String>,
    /// Last seen label.
    pub label: String,
    /// Last time the volume was seen online (unix seconds).
    pub last_seen_at: i64,
}

/// A library root folder.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Root {
    /// Row id.
    pub id: RootId,
    /// Volume the root is on.
    pub volume_id: VolumeId,
    /// Path relative to the volume root (normalised). The only volume-relative path in the store.
    pub rel_path: String,
    /// Absolute path of the root when it was added (resolved through its volume), for display.
    pub display_path: String,
    /// When it was added (unix seconds).
    pub added_at: i64,
    /// When a scan of it last completed.
    pub last_scanned_at: Option<i64>,
}

/// Result of [`Store::add_root`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AddRootOutcome {
    /// The new root.
    pub root_id: RootId,
    /// Existing roots that were below it and have been merged into it.
    pub absorbed: Vec<RootId>,
}

const ROOT_COLS: &str = "id, volume_id, rel_path, display_path, added_at, last_scanned_at";

fn root_from_row(row: &Row<'_>) -> rusqlite::Result<Root> {
    Ok(Root {
        id: row.get(0)?,
        volume_id: row.get(1)?,
        rel_path: row.get(2)?,
        display_path: row.get(3)?,
        added_at: row.get(4)?,
        last_scanned_at: row.get(5)?,
    })
}

impl Store {
    // ---- volumes ----------------------------------------------------------------------------

    /// Insert a volume or refresh its serial, label and last-seen time.
    pub fn upsert_volume(
        &self,
        volume_guid: &str,
        serial: Option<&str>,
        label: &str,
        now: i64,
    ) -> Result<VolumeId> {
        Ok(self.conn().query_row(
            "INSERT INTO volumes (volume_guid, serial, label, last_seen_at) VALUES (?1, ?2, ?3, ?4)
             ON CONFLICT (volume_guid) DO UPDATE SET
                serial = excluded.serial, label = excluded.label,
                last_seen_at = excluded.last_seen_at
             RETURNING id",
            params![volume_guid, serial, label, now],
            |row| row.get(0),
        )?)
    }

    /// Re-identify a known volume whose GUID changed (e.g. the mount manager re-assigned it) but
    /// that was recognised by serial and label: it keeps its id and so all its roots and tracks.
    /// Fails with [`StoreError::Invalid`] if another volume row already has `volume_guid`.
    pub fn rebind_volume(
        &self,
        id: VolumeId,
        volume_guid: &str,
        serial: Option<&str>,
        label: &str,
        now: i64,
    ) -> Result<()> {
        self.atomic(|s| {
            let taken: Option<VolumeId> = s
                .conn()
                .query_row(
                    "SELECT id FROM volumes WHERE volume_guid = ?1 AND id <> ?2",
                    params![volume_guid, id],
                    |row| row.get(0),
                )
                .optional()?;
            if let Some(other) = taken {
                return Err(StoreError::Invalid(format!(
                    "volume id {} already uses {volume_guid}",
                    other.0
                )));
            }
            let n = s.conn().execute(
                "UPDATE volumes SET volume_guid = ?2, serial = ?3, label = ?4, last_seen_at = ?5
                 WHERE id = ?1",
                params![id, volume_guid, serial, label, now],
            )?;
            if n == 0 {
                return Err(StoreError::NotFound("volume"));
            }
            Ok(())
        })
    }

    /// All known volumes.
    pub fn list_volumes(&self) -> Result<Vec<Volume>> {
        let mut stmt = self.conn().prepare(
            "SELECT id, volume_guid, serial, label, last_seen_at FROM volumes ORDER BY id",
        )?;
        let rows = stmt.query_map([], |row| {
            Ok(Volume {
                id: row.get(0)?,
                volume_guid: row.get(1)?,
                serial: row.get(2)?,
                label: row.get(3)?,
                last_seen_at: row.get(4)?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    // ---- roots ------------------------------------------------------------------------------

    /// Add a root. Rejects it ([`StoreError::RootCovered`]) if an existing root on the same volume
    /// is equal to or an ancestor of it. Existing roots below it are absorbed: their containers,
    /// locations and scan errors move to the new root with their root-relative paths prefixed by
    /// the child's offset below the new root, so embeddings (keyed by audio) and stars (keyed by
    /// group) are untouched. The new root has no completed scan yet, so it cannot be pruned until
    /// it has been scanned.
    pub fn add_root(
        &self,
        volume_id: VolumeId,
        rel_path: &str,
        display_path: &str,
        now: i64,
    ) -> Result<AddRootOutcome> {
        let rel = relpath::normalize(rel_path)?;
        self.atomic(|s| {
            let existing = s.roots_on_volume(volume_id)?;
            if let Some(cover) = existing
                .iter()
                .find(|root| relpath::is_within(&root.rel_path, &rel))
            {
                return Err(StoreError::RootCovered {
                    existing: cover.display_path.clone(),
                });
            }
            s.conn().execute(
                "INSERT INTO roots (volume_id, rel_path, display_path, added_at)
                 VALUES (?1, ?2, ?3, ?4)",
                params![volume_id, rel, display_path, now],
            )?;
            let new_id = RootId(s.conn().last_insert_rowid());
            let mut absorbed = Vec::new();
            for child in existing
                .iter()
                .filter(|root| relpath::is_strictly_within(&rel, &root.rel_path))
            {
                let prefix = relpath::strip_parent(&rel, &child.rel_path)
                    .ok_or_else(|| StoreError::Invalid("root nesting changed mid-call".into()))?;
                s.absorb_root(child.id, new_id, &prefix)?;
                absorbed.push(child.id);
            }
            Ok(AddRootOutcome {
                root_id: new_id,
                absorbed,
            })
        })
    }

    /// Move everything of `child` under `parent`, prefixing relative paths with `prefix`, then
    /// delete the (now empty) child root row.
    fn absorb_root(&self, child: RootId, parent: RootId, prefix: &str) -> Result<()> {
        let conn = self.conn();
        conn.execute(
            "UPDATE containers SET root_id = ?2,
                rel_path = CASE WHEN rel_path IS NULL THEN NULL ELSE ?3 || '/' || rel_path END
             WHERE root_id = ?1",
            params![child, parent, prefix],
        )?;
        conn.execute(
            "UPDATE locations SET root_id = ?2,
                rel_path = CASE WHEN rel_path IS NULL THEN NULL ELSE ?3 || '/' || rel_path END
             WHERE root_id = ?1",
            params![child, parent, prefix],
        )?;
        conn.execute(
            "UPDATE scan_errors SET root_id = ?2,
                location = CASE WHEN location = '' THEN ?3 ELSE ?3 || '/' || location END
             WHERE root_id = ?1",
            params![child, parent, prefix],
        )?;
        conn.execute(
            "UPDATE audio SET orphaned_root_id = ?2 WHERE orphaned_root_id = ?1",
            params![child, parent],
        )?;
        conn.execute("DELETE FROM roots WHERE id = ?1", params![child])?;
        Ok(())
    }

    fn roots_on_volume(&self, volume_id: VolumeId) -> Result<Vec<Root>> {
        let mut stmt = self.conn().prepare(&format!(
            "SELECT {ROOT_COLS} FROM roots WHERE volume_id = ?1 ORDER BY id"
        ))?;
        let rows = stmt.query_map(params![volume_id], root_from_row)?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// All roots.
    pub fn list_roots(&self) -> Result<Vec<Root>> {
        let mut stmt = self
            .conn()
            .prepare(&format!("SELECT {ROOT_COLS} FROM roots ORDER BY id"))?;
        let rows = stmt.query_map([], root_from_row)?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Fetch a root by id.
    pub fn get_root(&self, id: RootId) -> Result<Option<Root>> {
        Ok(self
            .conn()
            .query_row(
                &format!("SELECT {ROOT_COLS} FROM roots WHERE id = ?1"),
                params![id],
                root_from_row,
            )
            .optional()?)
    }

    /// Record that a scan of the root completed.
    pub fn set_root_scanned(&self, id: RootId, at: i64) -> Result<()> {
        let n = self.conn().execute(
            "UPDATE roots SET last_scanned_at = ?2 WHERE id = ?1",
            params![id, at],
        )?;
        if n == 0 {
            return Err(StoreError::NotFound("root"));
        }
        Ok(())
    }

    /// Explicitly remove a root (user action) with its containers, locations and scan errors, then
    /// garbage-collect the audio that no other root still references. Only audio that lost a
    /// location here, or that this root's scans orphaned, is collected.
    pub fn remove_root(&self, id: RootId) -> Result<GcReport> {
        self.atomic(|s| {
            let lost = s.query_audio_ids(
                "SELECT DISTINCT audio_id FROM locations WHERE root_id = ?1",
                params![id],
            )?;
            let n = s
                .conn()
                .execute("DELETE FROM roots WHERE id = ?1", params![id])?;
            if n == 0 {
                return Err(StoreError::NotFound("root"));
            }
            s.gc_audio_ids(&lost, Some((id, Generation(i64::MAX))))
        })
    }

    /// The newest generation handed out so far (0 before the first scan).
    pub(crate) fn current_generation(&self) -> Result<i64> {
        Ok(self
            .get_meta("scan_generation")?
            .and_then(|v| v.parse::<i64>().ok())
            .unwrap_or(0))
    }

    /// Start a new scan generation (monotonic, persisted).
    pub fn begin_generation(&self) -> Result<Generation> {
        self.atomic(|s| {
            let next = s.current_generation()? + 1;
            s.set_meta("scan_generation", &next.to_string())?;
            Ok(Generation(next))
        })
    }
}
