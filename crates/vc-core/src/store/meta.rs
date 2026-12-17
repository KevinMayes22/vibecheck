//! Key/value meta, stars, pack overrides and scan errors.

use rusqlite::{OptionalExtension, params};

use super::{ContainerId, GroupId, Result, RootId, Store, TrackKind};

/// A recorded per-file scan error.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScanError {
    /// Row id.
    pub id: i64,
    /// Root being scanned.
    pub root_id: RootId,
    /// The on-disk zip the error was found in (its entries, inner zips or the zip itself), if any.
    /// Such errors are kept while a scan skips the unchanged zip.
    pub container_id: Option<ContainerId>,
    /// Human-readable location (path, or `zip > entry`).
    pub location: String,
    /// What went wrong.
    pub error: String,
    /// When (unix seconds).
    pub at: i64,
}

impl Store {
    /// Read a meta value.
    pub fn get_meta(&self, key: &str) -> Result<Option<String>> {
        Ok(self
            .conn()
            .query_row("SELECT value FROM meta WHERE key = ?1", params![key], |r| {
                r.get(0)
            })
            .optional()?)
    }

    /// Write a meta value.
    pub fn set_meta(&self, key: &str, value: &str) -> Result<()> {
        self.conn().execute(
            "INSERT INTO meta (key, value) VALUES (?1, ?2)
             ON CONFLICT (key) DO UPDATE SET value = excluded.value",
            params![key, value],
        )?;
        Ok(())
    }

    /// Forgets every remembered decode failure when the decoder version recorded in `meta` differs from `version`
    /// (or none was recorded), then records `version`. Returns whether the table was cleared. Called when the store
    /// opens, with [`crate::audio::DECODER_VERSION`].
    pub fn sync_decoder_version(&self, version: u32) -> Result<bool> {
        const KEY: &str = "decoder_version";
        let current = version.to_string();
        if self.get_meta(KEY)?.as_deref() == Some(current.as_str()) {
            return Ok(false);
        }
        self.atomic(|s| {
            s.conn().execute("DELETE FROM decode_failures", [])?;
            s.set_meta(KEY, &current)
        })?;
        Ok(true)
    }

    // ---- stars ------------------------------------------------------------------------------

    /// Star a group (idempotent; keeps the original time).
    pub fn star_group(&self, group: GroupId, at: i64) -> Result<()> {
        self.conn().execute(
            "INSERT OR IGNORE INTO stars (group_id, starred_at) VALUES (?1, ?2)",
            params![group, at],
        )?;
        Ok(())
    }

    /// Remove a star.
    pub fn unstar_group(&self, group: GroupId) -> Result<()> {
        self.conn()
            .execute("DELETE FROM stars WHERE group_id = ?1", params![group])?;
        Ok(())
    }

    /// Whether the group is starred.
    pub fn is_starred(&self, group: GroupId) -> Result<bool> {
        Ok(self
            .conn()
            .query_row(
                "SELECT 1 FROM stars WHERE group_id = ?1",
                params![group],
                |_| Ok(()),
            )
            .optional()?
            .is_some())
    }

    /// Starred groups, most recently starred first.
    pub fn list_starred(&self) -> Result<Vec<(GroupId, i64)>> {
        let mut stmt = self
            .conn()
            .prepare("SELECT group_id, starred_at FROM stars ORDER BY starred_at DESC, group_id")?;
        let rows = stmt.query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    // ---- pack overrides ---------------------------------------------------------------------

    /// Force the kind (Music/SFX) of every group in `pack`.
    pub fn set_pack_override(&self, pack: &str, kind: TrackKind) -> Result<()> {
        self.conn().execute(
            "INSERT INTO pack_overrides (pack, kind) VALUES (?1, ?2)
             ON CONFLICT (pack) DO UPDATE SET kind = excluded.kind",
            params![pack, kind],
        )?;
        Ok(())
    }

    /// Remove a pack override.
    pub fn clear_pack_override(&self, pack: &str) -> Result<()> {
        self.conn()
            .execute("DELETE FROM pack_overrides WHERE pack = ?1", params![pack])?;
        Ok(())
    }

    /// All pack overrides.
    pub fn list_pack_overrides(&self) -> Result<Vec<(String, TrackKind)>> {
        let mut stmt = self
            .conn()
            .prepare("SELECT pack, kind FROM pack_overrides ORDER BY pack")?;
        let rows = stmt.query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    // ---- scan errors ------------------------------------------------------------------------

    /// Record a per-file scan error.
    pub fn add_scan_error(
        &self,
        root_id: RootId,
        location: &str,
        error: &str,
        at: i64,
    ) -> Result<()> {
        self.add_scan_error_in(root_id, None, location, error, at)
    }

    /// Record a per-file scan error found inside the on-disk zip `container` (or the zip itself).
    pub fn add_scan_error_in(
        &self,
        root_id: RootId,
        container: Option<ContainerId>,
        location: &str,
        error: &str,
        at: i64,
    ) -> Result<()> {
        self.conn().execute(
            "INSERT INTO scan_errors (root_id, container_id, location, error, at)
             VALUES (?1, ?2, ?3, ?4, ?5)",
            params![root_id, container, location, error, at],
        )?;
        Ok(())
    }

    /// Start of a scan: clear the root's errors that are not tied to a zip (loose files and
    /// folders are all looked at again). Zip errors stay until that zip is re-read.
    pub fn clear_loose_scan_errors(&self, root_id: RootId) -> Result<usize> {
        Ok(self.conn().execute(
            "DELETE FROM scan_errors WHERE root_id = ?1 AND container_id IS NULL",
            params![root_id],
        )?)
    }

    /// A zip is about to be re-read: clear the errors found in it last time.
    pub fn clear_container_scan_errors(&self, container: ContainerId) -> Result<usize> {
        Ok(self.conn().execute(
            "DELETE FROM scan_errors WHERE container_id = ?1",
            params![container],
        )?)
    }

    /// Errors of a root, newest first.
    pub fn list_scan_errors(&self, root_id: RootId) -> Result<Vec<ScanError>> {
        let mut stmt = self.conn().prepare(
            "SELECT id, root_id, location, error, at, container_id FROM scan_errors
             WHERE root_id = ?1 ORDER BY at DESC, id DESC",
        )?;
        let rows = stmt.query_map(params![root_id], |row| {
            Ok(ScanError {
                id: row.get(0)?,
                root_id: row.get(1)?,
                container_id: row.get(5)?,
                location: row.get(2)?,
                error: row.get(3)?,
                at: row.get(4)?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// How many errors a root has recorded.
    pub fn count_scan_errors(&self, root_id: RootId) -> Result<u64> {
        let count: i64 = self.conn().query_row(
            "SELECT COUNT(*) FROM scan_errors WHERE root_id = ?1",
            params![root_id],
            |row| row.get(0),
        )?;
        Ok(u64::try_from(count).unwrap_or(0))
    }

    /// Clear a root's errors (typically at the start of its next scan).
    pub fn clear_scan_errors(&self, root_id: RootId) -> Result<usize> {
        Ok(self.conn().execute(
            "DELETE FROM scan_errors WHERE root_id = ?1",
            params![root_id],
        )?)
    }
}
