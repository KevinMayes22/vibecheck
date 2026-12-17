//! Library statistics for the CLI `stats` command.

use rusqlite::params;

use super::{Result, Store};

/// Counts describing the library, as shown by `vc-cli stats`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LibraryStats {
    /// Roots.
    pub roots: i64,
    /// On-disk zips.
    pub zips: i64,
    /// Inner (nested) zips.
    pub inner_zips: i64,
    /// Locations: loose files.
    pub loose_locations: i64,
    /// Locations: entries of on-disk zips.
    pub zip_locations: i64,
    /// Locations: entries of inner zips.
    pub nested_locations: i64,
    /// Unique audio contents.
    pub unique_audio: i64,
    /// Songs.
    pub songs: i64,
    /// Song versions (members of songs that are not embedded).
    pub versions: i64,
    /// Take groups.
    pub take_groups: i64,
    /// Singles.
    pub singles: i64,
    /// Groups of kind Music (pack overrides applied).
    pub music_groups: i64,
    /// Groups of kind SFX (pack overrides applied).
    pub sfx_groups: i64,
    /// Recorded scan errors (all roots).
    pub scan_errors: i64,
    /// Per model: `(model_id, audio with vectors, windows)`.
    pub models: Vec<(String, i64, i64)>,
}

impl Store {
    /// Counts for the whole library.
    pub fn library_stats(&self) -> Result<LibraryStats> {
        self.atomic(|s| {
            let one = |sql: &str| -> Result<i64> { Ok(s.conn().query_row(sql, [], |r| r.get(0))?) };
            let mut stats = LibraryStats {
                roots: one("SELECT COUNT(*) FROM roots")?,
                zips: one("SELECT COUNT(*) FROM containers WHERE rel_path IS NOT NULL")?,
                inner_zips: one("SELECT COUNT(*) FROM containers WHERE rel_path IS NULL")?,
                loose_locations: one("SELECT COUNT(*) FROM locations WHERE kind = 'loose'")?,
                zip_locations: one("SELECT COUNT(*) FROM locations WHERE kind = 'zip'")?,
                nested_locations: one("SELECT COUNT(*) FROM locations WHERE kind = 'nested'")?,
                unique_audio: one("SELECT COUNT(*) FROM audio")?,
                songs: one("SELECT COUNT(*) FROM groups WHERE type = 'song'")?,
                versions: one(
                    "SELECT COUNT(*) FROM group_members m JOIN groups g ON g.id = m.group_id
                     WHERE g.type = 'song' AND m.embedded = 0",
                )?,
                take_groups: one("SELECT COUNT(*) FROM groups WHERE type = 'takes'")?,
                singles: one("SELECT COUNT(*) FROM groups WHERE type = 'single'")?,
                scan_errors: one("SELECT COUNT(*) FROM scan_errors")?,
                ..LibraryStats::default()
            };
            for group in s.list_groups()? {
                match group.kind {
                    super::TrackKind::Music => stats.music_groups += 1,
                    super::TrackKind::Sfx => stats.sfx_groups += 1,
                }
            }
            let mut stmt = s.conn().prepare(
                "SELECT model_id, COUNT(DISTINCT audio_id), COUNT(*) FROM embeddings
                 GROUP BY model_id ORDER BY model_id",
            )?;
            stats.models = stmt
                .query_map(params![], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
                .collect::<rusqlite::Result<_>>()?;
            Ok(stats)
        })
    }
}
