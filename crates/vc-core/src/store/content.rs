//! Audio content, containers (zips) and locations, plus garbage collection.

use rusqlite::{OptionalExtension, Row, params};

use super::{
    AudioId, ContainerId, Generation, GroupId, LocationId, LocationKind, Result, RootId, Store,
    StoreError, relpath,
};

/// What to record about one piece of audio content.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct AudioSpec {
    /// Content size in bytes.
    pub size: i64,
    /// CRC32 of the content.
    pub crc32: u32,
    /// Duration, when decoded/probed.
    pub duration_sec: Option<f64>,
    /// Source sample rate, when known.
    pub sample_rate: Option<u32>,
    /// Tag title.
    pub title: Option<String>,
    /// Tag artist.
    pub artist: Option<String>,
    /// Tag album.
    pub album: Option<String>,
    /// Tagged BPM.
    pub bpm: Option<f64>,
}

/// A stored audio row.
#[derive(Debug, Clone, PartialEq)]
pub struct Audio {
    /// Row id.
    pub id: AudioId,
    /// Content fields.
    pub spec: AudioSpec,
}

/// Where a zip container lives.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ContainerSource {
    /// A zip file on disk, path relative to the owning root.
    OnDisk {
        /// Root-relative path (normalised by the store); never volume-relative.
        rel_path: String,
    },
    /// An inner zip: an entry of an on-disk container (one level of nesting only).
    Inner {
        /// The on-disk container holding the inner zip.
        parent: ContainerId,
        /// Entry path of the inner zip inside the parent.
        entry_path: String,
    },
}

/// A stored container row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Container {
    /// Row id.
    pub id: ContainerId,
    /// Owning root.
    pub root_id: RootId,
    /// Position.
    pub source: ContainerSource,
    /// `(size, mtime)` recorded when the last scan of this zip *completed*; `None` if never done.
    pub completed_stat: Option<(i64, i64)>,
}

impl Container {
    /// True when a completed scan recorded exactly this `(size, mtime)`; the zip can be skipped.
    pub fn is_unchanged(&self, size: i64, mtime: i64) -> bool {
        self.completed_stat == Some((size, mtime))
    }
}

/// Where a location lives, as passed in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LocationSource {
    /// A plain file; path relative to the owning root.
    Loose {
        /// Root-relative path (normalised by the store); never volume-relative.
        rel_path: String,
    },
    /// An entry of a container (on-disk zip -> kind `Zip`, inner zip -> kind `Nested`).
    Entry {
        /// The container holding the entry.
        container_id: ContainerId,
        /// Entry path inside the container (stored verbatim).
        entry_path: String,
    },
}

/// A stored location row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Location {
    /// Row id.
    pub id: LocationId,
    /// The audio content found here.
    pub audio_id: AudioId,
    /// Owning root.
    pub root_id: RootId,
    /// Loose / zip / nested.
    pub kind: LocationKind,
    /// Root-relative path (loose only).
    pub rel_path: Option<String>,
    /// Container (zip/nested only).
    pub container_id: Option<ContainerId>,
    /// Entry path inside the container (zip/nested only).
    pub entry_path: Option<String>,
    /// Size of the file or entry.
    pub size: i64,
    /// Modification time of the file or entry.
    pub mtime: i64,
}

/// Result of [`Store::record_track_report`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RecordedTrack {
    /// The audio content.
    pub audio_id: AudioId,
    /// Its location.
    pub location_id: LocationId,
    /// The audio this location held before, when the call re-pointed it to other content. Its
    /// in-memory copies (roots, online state) are stale until refreshed; it is not collected here.
    pub replaced_audio: Option<AudioId>,
}

/// What a garbage collection removed.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct GcReport {
    /// Audio rows (with vectors) deleted because no location remained.
    pub audio_deleted: usize,
    /// Groups deleted because no member remained.
    pub groups_deleted: usize,
    /// Ids of the deleted audio, so the in-memory vector matrix can drop their rows.
    pub audio_ids: Vec<AudioId>,
    /// Ids of the deleted groups.
    pub group_ids: Vec<GroupId>,
    /// Songs whose main audio was deleted, demoted to takes/single with every member now flagged
    /// embedded (their vectors still have to be computed; see [`Store::audio_missing_embeddings`]).
    pub demoted_group_ids: Vec<GroupId>,
    /// Audio that lost a location in this operation but survived (it still has another one), so
    /// in-memory copies of its locations (roots, online state) can be refreshed. Sorted, unique.
    pub touched_audio_ids: Vec<AudioId>,
}

/// The facts about one audio that search rows show and filter on.
#[derive(Debug, Clone, PartialEq)]
pub struct AudioFacts {
    /// Row id.
    pub id: AudioId,
    /// Duration, when known.
    pub duration_sec: Option<f64>,
    /// Tag title.
    pub title: Option<String>,
    /// Tag artist.
    pub artist: Option<String>,
    /// Tag album.
    pub album: Option<String>,
    /// Tagged BPM.
    pub bpm: Option<f64>,
    /// Roots holding at least one location of the audio (sorted, unique).
    pub roots: Vec<RootId>,
}

/// CTE `tree(id)`: container `?1` and every inner container below it.
const CONTAINER_TREE: &str = "WITH RECURSIVE tree(id) AS (
        SELECT id FROM containers WHERE id = ?1
        UNION ALL
        SELECT c.id FROM containers c JOIN tree t ON c.parent_container_id = t.id
    )";

const LOCATION_COLS: &str =
    "id, audio_id, root_id, kind, rel_path, container_id, entry_path, size, mtime";

fn location_from_row(row: &Row<'_>) -> rusqlite::Result<Location> {
    Ok(Location {
        id: row.get(0)?,
        audio_id: row.get(1)?,
        root_id: row.get(2)?,
        kind: row.get(3)?,
        rel_path: row.get(4)?,
        container_id: row.get(5)?,
        entry_path: row.get(6)?,
        size: row.get(7)?,
        mtime: row.get(8)?,
    })
}

const AUDIO_COLS: &str = "id, size, crc32, duration_sec, sample_rate, title, artist, album, bpm";

fn audio_from_row(row: &Row<'_>) -> rusqlite::Result<Audio> {
    Ok(Audio {
        id: row.get(0)?,
        spec: AudioSpec {
            size: row.get(1)?,
            crc32: row.get(2)?,
            duration_sec: row.get(3)?,
            sample_rate: row.get(4)?,
            title: row.get(5)?,
            artist: row.get(6)?,
            album: row.get(7)?,
            bpm: row.get(8)?,
        },
    })
}

fn container_from_row(row: &Row<'_>) -> rusqlite::Result<Container> {
    let rel_path: Option<String> = row.get(2)?;
    let parent: Option<ContainerId> = row.get(3)?;
    let entry_path: Option<String> = row.get(4)?;
    let size: Option<i64> = row.get(5)?;
    let mtime: Option<i64> = row.get(6)?;
    let source = match (rel_path, parent, entry_path) {
        (Some(rel_path), None, _) => ContainerSource::OnDisk { rel_path },
        (_, Some(parent), Some(entry_path)) => ContainerSource::Inner { parent, entry_path },
        _ => {
            return Err(rusqlite::Error::FromSqlConversionFailure(
                0,
                rusqlite::types::Type::Null,
                "container row violates its CHECK constraint".into(),
            ));
        }
    };
    Ok(Container {
        id: row.get(0)?,
        root_id: row.get(1)?,
        source,
        completed_stat: size.zip(mtime),
    })
}

const CONTAINER_COLS: &str = "id, root_id, rel_path, parent_container_id, entry_path, size, mtime";

impl Store {
    // ---- audio ------------------------------------------------------------------------------

    /// Insert audio content or return the existing row for `(size, crc32)`. Fields already known
    /// are kept unless the new spec supplies a value.
    ///
    /// An audio row without a location is garbage, but only [`Store::gc_orphans`] collects one that
    /// no scan marked (prune and root/container removal collect only what they orphaned
    /// themselves). Scanners should use [`Store::record_track`], which creates the audio and its first location
    /// in one [`Store::atomic`].
    pub fn upsert_audio(&self, spec: &AudioSpec) -> Result<AudioId> {
        let id = self.conn().query_row(
            "INSERT INTO audio (size, crc32, duration_sec, sample_rate, title, artist, album, bpm)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)
             ON CONFLICT (size, crc32) DO UPDATE SET
                duration_sec = COALESCE(excluded.duration_sec, duration_sec),
                sample_rate  = COALESCE(excluded.sample_rate, sample_rate),
                title        = COALESCE(excluded.title, title),
                artist       = COALESCE(excluded.artist, artist),
                album        = COALESCE(excluded.album, album),
                bpm          = COALESCE(excluded.bpm, bpm)
             RETURNING id",
            params![
                spec.size,
                spec.crc32,
                spec.duration_sec,
                spec.sample_rate,
                spec.title,
                spec.artist,
                spec.album,
                spec.bpm
            ],
            |row| row.get(0),
        )?;
        Ok(id)
    }

    /// Record one track in a single atomic step: the audio content plus its (first or updated)
    /// location, marked seen. Returns `(audio, location)`. Prefer this over calling
    /// [`Store::upsert_audio`] and [`Store::upsert_location`] separately.
    pub fn record_track(
        &self,
        audio: &AudioSpec,
        root_id: RootId,
        source: &LocationSource,
        size: i64,
        mtime: i64,
        seen: Generation,
    ) -> Result<(AudioId, LocationId)> {
        let r = self.record_track_report(audio, root_id, source, size, mtime, seen)?;
        Ok((r.audio_id, r.location_id))
    }

    /// [`Store::record_track`], also reporting the audio the location held before when it was
    /// re-pointed (content changed in place), so the search index can refresh that audio too.
    pub fn record_track_report(
        &self,
        audio: &AudioSpec,
        root_id: RootId,
        source: &LocationSource,
        size: i64,
        mtime: i64,
        seen: Generation,
    ) -> Result<RecordedTrack> {
        self.atomic(|s| {
            let audio_id = s.upsert_audio(audio)?;
            let (location_id, replaced_audio) =
                s.upsert_location_report(audio_id, root_id, source, size, mtime, seen)?;
            Ok(RecordedTrack {
                audio_id,
                location_id,
                replaced_audio,
            })
        })
    }

    /// Look up content by `(size, crc32)`.
    pub fn find_audio(&self, size: i64, crc32: u32) -> Result<Option<Audio>> {
        Ok(self
            .conn()
            .query_row(
                &format!("SELECT {AUDIO_COLS} FROM audio WHERE size = ?1 AND crc32 = ?2"),
                params![size, crc32],
                audio_from_row,
            )
            .optional()?)
    }

    /// Fetch audio by id.
    pub fn get_audio(&self, id: AudioId) -> Result<Option<Audio>> {
        Ok(self
            .conn()
            .query_row(
                &format!("SELECT {AUDIO_COLS} FROM audio WHERE id = ?1"),
                params![id],
                audio_from_row,
            )
            .optional()?)
    }

    /// Number of audio rows.
    pub fn count_audio(&self) -> Result<i64> {
        Ok(self
            .conn()
            .query_row("SELECT COUNT(*) FROM audio", [], |row| row.get(0))?)
    }

    // ---- containers -------------------------------------------------------------------------

    fn container_by_id(&self, id: ContainerId) -> Result<Option<Container>> {
        Ok(self
            .conn()
            .query_row(
                &format!("SELECT {CONTAINER_COLS} FROM containers WHERE id = ?1"),
                params![id],
                container_from_row,
            )
            .optional()?)
    }

    /// Fetch a container by id.
    pub fn get_container(&self, id: ContainerId) -> Result<Option<Container>> {
        self.container_by_id(id)
    }

    /// The stored inner zip at `entry_path` inside the on-disk zip `parent`, if any (nothing is created).
    pub fn find_inner_container(
        &self,
        parent: ContainerId,
        entry_path: &str,
    ) -> Result<Option<ContainerId>> {
        Ok(self
            .conn()
            .query_row(
                "SELECT id FROM containers WHERE parent_container_id = ?1 AND entry_path = ?2",
                params![parent, entry_path],
                |row| row.get(0).map(ContainerId),
            )
            .optional()?)
    }

    /// Find or create a container and mark it seen in `seen`. A new container has no completed
    /// stat, so it is scanned; an existing one keeps its stat (compare with
    /// [`Container::is_unchanged`]). Only one level of nesting is allowed.
    pub fn ensure_container(
        &self,
        root_id: RootId,
        source: &ContainerSource,
        seen: Generation,
    ) -> Result<Container> {
        self.atomic(|s| {
            let existing = match source {
                ContainerSource::OnDisk { rel_path } => {
                    let rel = relpath::normalize(rel_path)?;
                    if rel.is_empty() {
                        return Err(StoreError::Invalid("container path is empty".into()));
                    }
                    s.conn()
                        .query_row(
                            &format!(
                                "SELECT {CONTAINER_COLS} FROM containers
                                 WHERE root_id = ?1 AND rel_path = ?2"
                            ),
                            params![root_id, rel],
                            container_from_row,
                        )
                        .optional()?
                }
                ContainerSource::Inner { parent, entry_path } => {
                    let parent_row = s
                        .container_by_id(*parent)?
                        .ok_or(StoreError::NotFound("parent container"))?;
                    if !matches!(parent_row.source, ContainerSource::OnDisk { .. }) {
                        return Err(StoreError::Invalid(
                            "zips nested deeper than one level are not stored".into(),
                        ));
                    }
                    if parent_row.root_id != root_id {
                        return Err(StoreError::Invalid(
                            "parent container belongs to another root".into(),
                        ));
                    }
                    s.conn()
                        .query_row(
                            &format!(
                                "SELECT {CONTAINER_COLS} FROM containers
                                 WHERE parent_container_id = ?1 AND entry_path = ?2"
                            ),
                            params![parent, entry_path],
                            container_from_row,
                        )
                        .optional()?
                }
            };
            if let Some(existing) = existing {
                s.conn().execute(
                    "UPDATE containers SET seen_gen = ?2 WHERE id = ?1",
                    params![existing.id, seen],
                )?;
                return Ok(existing);
            }
            match source {
                ContainerSource::OnDisk { rel_path } => {
                    s.conn().execute(
                        "INSERT INTO containers (root_id, rel_path, seen_gen) VALUES (?1, ?2, ?3)",
                        params![root_id, relpath::normalize(rel_path)?, seen],
                    )?;
                }
                ContainerSource::Inner { parent, entry_path } => {
                    s.conn().execute(
                        "INSERT INTO containers (root_id, parent_container_id, entry_path, seen_gen)
                         VALUES (?1, ?2, ?3, ?4)",
                        params![root_id, parent, entry_path, seen],
                    )?;
                }
            }
            let id = ContainerId(s.conn().last_insert_rowid());
            s.container_by_id(id)?
                .ok_or(StoreError::NotFound("container"))
        })
    }

    /// Record `(size, mtime)` after every entry of the zip was scanned. Call this last: until it is
    /// called the zip is treated as changed and re-read.
    pub fn complete_container(&self, id: ContainerId, size: i64, mtime: i64) -> Result<()> {
        let n = self.conn().execute(
            "UPDATE containers SET size = ?2, mtime = ?3 WHERE id = ?1",
            params![id, size, mtime],
        )?;
        if n == 0 {
            return Err(StoreError::NotFound("container"));
        }
        Ok(())
    }

    /// Mark a skipped (unchanged) container, its inner containers and every location inside as seen
    /// so [`Store::prune_unseen`] keeps them.
    pub fn mark_container_seen(&self, id: ContainerId, seen: Generation) -> Result<()> {
        self.atomic(|s| {
            s.conn().execute(
                &format!(
                    "{CONTAINER_TREE} UPDATE containers SET seen_gen = ?2 WHERE id IN (SELECT id FROM tree)"
                ),
                params![id, seen],
            )?;
            s.conn().execute(
                &format!(
                    "{CONTAINER_TREE} UPDATE locations SET seen_gen = ?2
                     WHERE container_id IN (SELECT id FROM tree)"
                ),
                params![id, seen],
            )?;
            Ok(())
        })
    }

    /// Mark everything of `root_id` at or below the root-relative `rel_prefix` as seen: loose
    /// files, on-disk zips (with their inner zips) and every entry inside them. Scanner error paths
    /// call this for a directory that could not be listed or a zip that failed to open, so the
    /// rows already stored there are kept rather than pruned. `""` marks the whole root.
    pub fn mark_subtree_seen(
        &self,
        root_id: RootId,
        rel_prefix: &str,
        seen: Generation,
    ) -> Result<()> {
        let prefix = relpath::normalize(rel_prefix)?;
        self.atomic(|s| {
            let ids_within = |sql: &str| -> Result<Vec<i64>> {
                let mut stmt = s.conn().prepare(sql)?;
                let rows = stmt.query_map(params![root_id], |row| {
                    Ok((row.get::<_, i64>(0)?, row.get::<_, String>(1)?))
                })?;
                let mut ids = Vec::new();
                for row in rows {
                    let (id, rel) = row?;
                    if relpath::is_within(&prefix, &rel) {
                        ids.push(id);
                    }
                }
                Ok(ids)
            };
            let locations = ids_within(
                "SELECT id, rel_path FROM locations WHERE root_id = ?1 AND kind = 'loose'",
            )?;
            let containers = ids_within(
                "SELECT id, rel_path FROM containers
                 WHERE root_id = ?1 AND rel_path IS NOT NULL",
            )?;
            for id in locations {
                s.conn().execute(
                    "UPDATE locations SET seen_gen = ?2 WHERE id = ?1",
                    params![id, seen],
                )?;
            }
            for id in containers {
                s.mark_container_seen(ContainerId(id), seen)?;
            }
            Ok(())
        })
    }

    /// Explicitly remove a container with everything inside it, then garbage-collect.
    /// Not for scan pruning (use [`Store::prune_unseen`], which checks availability).
    /// Only audio that lost a location through this removal is collected.
    pub fn remove_container(&self, id: ContainerId) -> Result<GcReport> {
        self.atomic(|s| {
            let Some(container) = s.container_by_id(id)? else {
                return Ok(GcReport::default());
            };
            let lost = s.query_audio_ids(
                &format!(
                    "{CONTAINER_TREE} SELECT DISTINCT audio_id FROM locations
                     WHERE container_id IN (SELECT id FROM tree)"
                ),
                params![id],
            )?;
            s.conn()
                .execute("DELETE FROM containers WHERE id = ?1", params![id])?;
            s.gc_audio_ids(&lost, container.root_id, None)
        })
    }

    // ---- locations --------------------------------------------------------------------------

    /// Insert or update a location and mark it seen. An existing location at the same place is
    /// re-pointed at `audio_id` (content changed in place). The previously referenced audio is
    /// **not** collected here, even if this was its last location: the same content may merely have
    /// moved to a path scanned later in the same pass, and collecting it now would lose its
    /// vectors, group and star. Instead the old audio is always marked as orphaned by this root and
    /// generation, even while it has other locations (another root's prune may remove those before
    /// this root's scan reaches the moved copy). Only a completed prune of this root (or removing
    /// it) collects it; collections on behalf of other roots skip it, so a scan of another root can
    /// never lose it. Gaining a location clears the mark.
    pub fn upsert_location(
        &self,
        audio_id: AudioId,
        root_id: RootId,
        source: &LocationSource,
        size: i64,
        mtime: i64,
        seen: Generation,
    ) -> Result<LocationId> {
        Ok(self
            .upsert_location_report(audio_id, root_id, source, size, mtime, seen)?
            .0)
    }

    /// [`Store::upsert_location`], also returning the audio the location held before if it changed.
    fn upsert_location_report(
        &self,
        audio_id: AudioId,
        root_id: RootId,
        source: &LocationSource,
        size: i64,
        mtime: i64,
        seen: Generation,
    ) -> Result<(LocationId, Option<AudioId>)> {
        self.atomic(|s| {
            let (kind, rel_path, container_id, entry_path) = match source {
                LocationSource::Loose { rel_path } => {
                    let rel = relpath::normalize(rel_path)?;
                    if rel.is_empty() {
                        return Err(StoreError::Invalid("file path is empty".into()));
                    }
                    (LocationKind::Loose, Some(rel), None, None)
                }
                LocationSource::Entry {
                    container_id,
                    entry_path,
                } => {
                    let container = s
                        .container_by_id(*container_id)?
                        .ok_or(StoreError::NotFound("container"))?;
                    if container.root_id != root_id {
                        return Err(StoreError::Invalid(
                            "container belongs to another root".into(),
                        ));
                    }
                    let kind = match container.source {
                        ContainerSource::OnDisk { .. } => LocationKind::Zip,
                        ContainerSource::Inner { .. } => LocationKind::Nested,
                    };
                    (kind, None, Some(*container_id), Some(entry_path.clone()))
                }
            };

            let existing: Option<(LocationId, AudioId)> = match (&rel_path, container_id) {
                (Some(rel), _) => s
                    .conn()
                    .query_row(
                        "SELECT id, audio_id FROM locations
                         WHERE kind = 'loose' AND root_id = ?1 AND rel_path = ?2",
                        params![root_id, rel],
                        |row| Ok((row.get(0)?, row.get(1)?)),
                    )
                    .optional()?,
                (None, Some(container)) => s
                    .conn()
                    .query_row(
                        "SELECT id, audio_id FROM locations
                         WHERE container_id = ?1 AND entry_path = ?2",
                        params![container, entry_path],
                        |row| Ok((row.get(0)?, row.get(1)?)),
                    )
                    .optional()?,
                (None, None) => None,
            };

            if let Some((id, old_audio)) = existing {
                s.conn().execute(
                    "UPDATE locations SET audio_id = ?2, size = ?3, mtime = ?4, seen_gen = ?5
                     WHERE id = ?1",
                    params![id, audio_id, size, mtime, seen],
                )?;
                if old_audio != audio_id {
                    s.conn().execute(
                        "UPDATE audio SET orphaned_root_id = ?2, orphaned_gen = ?3 WHERE id = ?1",
                        params![old_audio, root_id, seen],
                    )?;
                    s.clear_orphan_mark(audio_id)?;
                    return Ok((id, Some(old_audio)));
                }
                return Ok((id, None));
            }
            s.conn().execute(
                "INSERT INTO locations
                    (audio_id, root_id, kind, rel_path, container_id, entry_path, size, mtime, seen_gen)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
                params![
                    audio_id,
                    root_id,
                    kind,
                    rel_path,
                    container_id,
                    entry_path,
                    size,
                    mtime,
                    seen
                ],
            )?;
            let id = LocationId(s.conn().last_insert_rowid());
            s.clear_orphan_mark(audio_id)?;
            Ok((id, None))
        })
    }

    fn clear_orphan_mark(&self, audio_id: AudioId) -> Result<()> {
        self.conn().execute(
            "UPDATE audio SET orphaned_root_id = NULL, orphaned_gen = NULL
             WHERE id = ?1 AND orphaned_root_id IS NOT NULL",
            params![audio_id],
        )?;
        Ok(())
    }

    /// Mark loose-file or entry locations seen (for files skipped as unchanged).
    pub fn mark_locations_seen(&self, ids: &[LocationId], seen: Generation) -> Result<()> {
        self.atomic(|s| {
            let mut stmt = s
                .conn()
                .prepare_cached("UPDATE locations SET seen_gen = ?2 WHERE id = ?1")?;
            for id in ids {
                stmt.execute(params![id, seen])?;
            }
            Ok(())
        })
    }

    /// Fetch a location by id.
    pub fn get_location(&self, id: LocationId) -> Result<Option<Location>> {
        Ok(self
            .conn()
            .query_row(
                &format!("SELECT {LOCATION_COLS} FROM locations WHERE id = ?1"),
                params![id],
                location_from_row,
            )
            .optional()?)
    }

    /// The loose-file location at `rel_path` in `root_id`, for the skip-unchanged check.
    pub fn find_loose_location(&self, root_id: RootId, rel_path: &str) -> Result<Option<Location>> {
        let rel = relpath::normalize(rel_path)?;
        Ok(self
            .conn()
            .query_row(
                &format!(
                    "SELECT {LOCATION_COLS} FROM locations
                     WHERE kind = 'loose' AND root_id = ?1 AND rel_path = ?2"
                ),
                params![root_id, rel],
                location_from_row,
            )
            .optional()?)
    }

    /// All locations inside a container (to match entries by size + CRC32 when a zip changed).
    pub fn locations_in_container(&self, container_id: ContainerId) -> Result<Vec<Location>> {
        let mut stmt = self.conn().prepare(&format!(
            "SELECT {LOCATION_COLS} FROM locations WHERE container_id = ?1 ORDER BY id"
        ))?;
        let rows = stmt.query_map(params![container_id], location_from_row)?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Every location of an audio, oldest first.
    pub fn locations_for_audio(&self, audio_id: AudioId) -> Result<Vec<Location>> {
        let mut stmt = self.conn().prepare(&format!(
            "SELECT {LOCATION_COLS} FROM locations WHERE audio_id = ?1 ORDER BY id"
        ))?;
        let rows = stmt.query_map(params![audio_id], location_from_row)?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Number of locations in a root (sidebar track count).
    pub fn count_locations(&self, root_id: RootId) -> Result<i64> {
        Ok(self.conn().query_row(
            "SELECT COUNT(*) FROM locations WHERE root_id = ?1",
            params![root_id],
            |row| row.get(0),
        )?)
    }

    /// The location to play/drag/reveal: online volumes first, then loose < zip < nested, then the
    /// oldest location. `is_online` answers for a volume id (the store holds no runtime state).
    pub fn preferred_location(
        &self,
        audio_id: AudioId,
        is_online: impl Fn(super::VolumeId) -> bool,
    ) -> Result<Option<Location>> {
        let mut stmt = self.conn().prepare(
            "SELECT l.id, l.audio_id, l.root_id, l.kind, l.rel_path, l.container_id, l.entry_path,
                    l.size, l.mtime, r.volume_id
             FROM locations l JOIN roots r ON r.id = l.root_id
             WHERE l.audio_id = ?1",
        )?;
        let rows = stmt.query_map(params![audio_id], |row| {
            Ok((location_from_row(row)?, row.get::<_, super::VolumeId>(9)?))
        })?;
        let mut best: Option<(bool, LocationKind, LocationId, Location)> = None;
        for row in rows {
            let (location, volume) = row?;
            let key = (!is_online(volume), location.kind, location.id);
            let better = best
                .as_ref()
                .is_none_or(|(offline, kind, id, _)| key < (*offline, *kind, *id));
            if better {
                best = Some((key.0, key.1, key.2, location));
            }
        }
        Ok(best.map(|(_, _, _, location)| location))
    }

    /// Explicitly remove one location; the audio (and vectors) go only if it was the last one.
    pub fn remove_location(&self, id: LocationId) -> Result<GcReport> {
        self.atomic(|s| {
            let row: Option<(AudioId, RootId)> = s
                .conn()
                .query_row(
                    "SELECT audio_id, root_id FROM locations WHERE id = ?1",
                    params![id],
                    |row| Ok((row.get(0)?, row.get(1)?)),
                )
                .optional()?;
            let Some((audio, root)) = row else {
                return Ok(GcReport::default());
            };
            s.conn()
                .execute("DELETE FROM locations WHERE id = ?1", params![id])?;
            s.gc_audio_ids(&[audio], root, None)
        })
    }

    // ---- garbage collection -----------------------------------------------------------------

    /// Audio ids returned by `sql` (first column).
    pub(crate) fn query_audio_ids(
        &self,
        sql: &str,
        params: impl rusqlite::Params,
    ) -> Result<Vec<AudioId>> {
        let mut stmt = self.conn().prepare(sql)?;
        let ids = stmt
            .query_map(params, |row| row.get(0))?
            .collect::<rusqlite::Result<_>>()?;
        Ok(ids)
    }

    /// Scoped garbage collection on behalf of `root` (the root a prune or removal acts on):
    /// delete those of `candidates` that have no location left, except audio that **another**
    /// root's scan marked as orphaned by re-pointing (that root's own prune decides: its scan may
    /// still find the moved copy), plus the location-less audio that `root` itself orphaned at or
    /// before `orphans_up_to` (see [`Store::upsert_location`]); then drop groups left without
    /// members. Audio outside this scope is never touched, even when it has no location.
    pub(crate) fn gc_audio_ids(
        &self,
        candidates: &[AudioId],
        root: RootId,
        orphans_up_to: Option<Generation>,
    ) -> Result<GcReport> {
        let mut audio_ids: Vec<AudioId> = Vec::new();
        {
            let mut stmt = self.conn().prepare_cached(
                "DELETE FROM audio WHERE id = ?1
                   AND NOT EXISTS (SELECT 1 FROM locations WHERE audio_id = ?1)
                   AND (orphaned_root_id IS NULL OR orphaned_root_id = ?2)
                 RETURNING id",
            )?;
            for id in candidates {
                for deleted in stmt.query_map(params![id, root], |row| row.get(0))? {
                    audio_ids.push(deleted?);
                }
            }
        }
        if let Some(completed) = orphans_up_to {
            audio_ids.extend(self.query_audio_ids(
                "DELETE FROM audio
                 WHERE orphaned_root_id = ?1 AND orphaned_gen <= ?2
                   AND NOT EXISTS (SELECT 1 FROM locations WHERE locations.audio_id = audio.id)
                 RETURNING id",
                params![root, completed],
            )?);
        }
        let deleted: std::collections::HashSet<AudioId> = audio_ids.iter().copied().collect();
        let mut touched_audio_ids: Vec<AudioId> = candidates
            .iter()
            .copied()
            .filter(|id| !deleted.contains(id))
            .collect();
        touched_audio_ids.sort();
        touched_audio_ids.dedup();
        let mut report = GcReport {
            audio_deleted: audio_ids.len(),
            audio_ids,
            touched_audio_ids,
            ..GcReport::default()
        };
        if report.audio_deleted > 0 {
            report.group_ids = self.delete_empty_groups()?;
            report.groups_deleted = report.group_ids.len();
            report.demoted_group_ids = self.demote_headless_songs()?;
        }
        Ok(report)
    }

    /// Explicit maintenance: delete every audio without a location whatever orphaned it, and every
    /// group without members. Scan pruning and removals use scoped collection instead, because a
    /// location-less audio may belong to a scan of another root that was cancelled.
    pub fn gc_orphans(&self) -> Result<GcReport> {
        self.atomic(|s| {
            let mut stmt = s.conn().prepare_cached(
                "DELETE FROM audio WHERE NOT EXISTS
                    (SELECT 1 FROM locations WHERE locations.audio_id = audio.id)
                 RETURNING id",
            )?;
            let audio_ids: Vec<AudioId> = stmt
                .query_map([], |row| row.get(0))?
                .collect::<rusqlite::Result<_>>()?;
            let group_ids = s.delete_empty_groups()?;
            let demoted_group_ids = s.demote_headless_songs()?;
            Ok(GcReport {
                audio_deleted: audio_ids.len(),
                groups_deleted: group_ids.len(),
                audio_ids,
                group_ids,
                demoted_group_ids,
                touched_audio_ids: Vec::new(),
            })
        })
    }

    // ---- search facts -----------------------------------------------------------------------

    /// Search facts of every audio, ordered by id.
    pub fn list_audio_facts(&self) -> Result<Vec<AudioFacts>> {
        self.atomic(|s| {
            let mut facts: Vec<AudioFacts> = {
                let mut stmt = s
                    .conn()
                    .prepare(&format!("{AUDIO_FACTS_SQL} ORDER BY id"))?;
                stmt.query_map([], audio_facts_from_row)?
                    .collect::<rusqlite::Result<_>>()?
            };
            let mut stmt = s.conn().prepare(
                "SELECT DISTINCT audio_id, root_id FROM locations ORDER BY audio_id, root_id",
            )?;
            let mut rows = stmt.query([])?;
            let mut i = 0;
            while let Some(row) = rows.next()? {
                let audio: AudioId = row.get(0)?;
                while i < facts.len() && facts[i].id < audio {
                    i += 1;
                }
                if let Some(f) = facts.get_mut(i).filter(|f| f.id == audio) {
                    f.roots.push(row.get(1)?);
                }
            }
            Ok(facts)
        })
    }

    /// Search facts of these audio, in the given order; ids that do not exist are left out.
    pub fn audio_facts(&self, ids: &[AudioId]) -> Result<Vec<AudioFacts>> {
        self.atomic(|s| {
            let mut out = Vec::with_capacity(ids.len());
            let mut audio = s
                .conn()
                .prepare_cached(&format!("{AUDIO_FACTS_SQL} WHERE id = ?1"))?;
            let mut roots = s.conn().prepare_cached(
                "SELECT DISTINCT root_id FROM locations WHERE audio_id = ?1 ORDER BY root_id",
            )?;
            for &id in ids {
                let Some(mut facts) = audio
                    .query_row(params![id], audio_facts_from_row)
                    .optional()?
                else {
                    continue;
                };
                facts.roots = roots
                    .query_map(params![id], |row| row.get(0))?
                    .collect::<rusqlite::Result<_>>()?;
                out.push(facts);
            }
            Ok(out)
        })
    }
}

const AUDIO_FACTS_SQL: &str = "SELECT id, duration_sec, title, artist, album, bpm FROM audio";

fn audio_facts_from_row(row: &Row<'_>) -> rusqlite::Result<AudioFacts> {
    Ok(AudioFacts {
        id: row.get(0)?,
        duration_sec: row.get(1)?,
        title: row.get(2)?,
        artist: row.get(3)?,
        album: row.get(4)?,
        bpm: row.get(5)?,
        roots: Vec::new(),
    })
}
