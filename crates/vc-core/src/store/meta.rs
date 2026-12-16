//! Key/value meta, stars, pack overrides and scan errors.

use rusqlite::{OptionalExtension, params};

use super::{GroupId, Result, RootId, Store, TrackKind};

/// A recorded per-file scan error.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScanError {
    /// Row id.
    pub id: i64,
    /// Root being scanned.
    pub root_id: RootId,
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
        self.conn().execute(
            "INSERT INTO scan_errors (root_id, location, error, at) VALUES (?1, ?2, ?3, ?4)",
            params![root_id, location, error, at],
        )?;
        Ok(())
    }

    /// Errors of a root, newest first.
    pub fn list_scan_errors(&self, root_id: RootId) -> Result<Vec<ScanError>> {
        let mut stmt = self.conn().prepare(
            "SELECT id, root_id, location, error, at FROM scan_errors
             WHERE root_id = ?1 ORDER BY at DESC, id DESC",
        )?;
        let rows = stmt.query_map(params![root_id], |row| {
            Ok(ScanError {
                id: row.get(0)?,
                root_id: row.get(1)?,
                location: row.get(2)?,
                error: row.get(3)?,
                at: row.get(4)?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Clear a root's errors (typically at the start of its next scan).
    pub fn clear_scan_errors(&self, root_id: RootId) -> Result<usize> {
        Ok(self.conn().execute(
            "DELETE FROM scan_errors WHERE root_id = ?1",
            params![root_id],
        )?)
    }
}
