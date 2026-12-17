//! Songs (Main + versions), take groups and singles.
//!
//! Invariant: an audio belongs to at most one group (`group_members.audio_id` is UNIQUE). A group
//! is therefore found by its members, and re-submitting the same song (e.g. through a zip and an
//! extracted copy, whose audio dedupes to the same ids) yields the same group and keeps its star.
//!
//! Pack, name and kind are deterministic when identical audio lives in two packs: they come from
//! the spec's [`GroupSpec::source`] location and are kept while that location exists and still
//! holds a member; specs derived from another location do not overwrite them (no last-writer-wins).
//!
//! A song whose main audio is garbage-collected (`main_audio_id` becomes NULL) is demoted by the
//! collection to a takes group (or single) with every member embedded, keeping its id and star, so
//! its versions become searchable once embedded ([`Store::audio_missing_embeddings`]) instead of
//! being hidden in a headless song.

use std::collections::HashSet;

use rusqlite::{OptionalExtension, params};

use super::{AudioId, GroupId, GroupType, LocationId, Result, Store, StoreError, TrackKind};

/// One member of a group to record.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GroupMemberSpec {
    /// The audio.
    pub audio_id: AudioId,
    /// Display label (`Main`, `Intensity 2`, `Cut 30`, `A`, `01`, ...).
    pub label: String,
    /// Sort key within the group.
    pub sort: i64,
    /// Whether this member is decoded and embedded.
    pub embedded: bool,
}

/// A group to create or update.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GroupSpec {
    /// Song, takes or single.
    pub group_type: GroupType,
    /// Pack name (vendor timestamp suffix already stripped by the scanner).
    pub pack: String,
    /// Song / sound name.
    pub name: String,
    /// Music or SFX as decided by the scanner (a pack override still wins on read).
    pub kind: TrackKind,
    /// The `Main` audio; required for songs, forbidden otherwise.
    pub main_audio_id: Option<AudioId>,
    /// Members (for a song: Main plus versions; takes: all takes; single: exactly one).
    pub members: Vec<GroupMemberSpec>,
    /// The location `pack`, `name` and `kind` were derived from (normally the main / first
    /// member's location in this scan). Must hold one of the members. While the stored source is
    /// alive, a spec from a different source does not change pack/name/kind. `None` = unknown:
    /// overwrites only a group without a live source.
    pub source: Option<LocationId>,
}

/// A stored member.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GroupMember {
    /// The audio.
    pub audio_id: AudioId,
    /// Display label.
    pub label: String,
    /// Sort key.
    pub sort: i64,
    /// Whether embedded.
    pub embedded: bool,
}

/// A stored group.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Group {
    /// Row id.
    pub id: GroupId,
    /// Song, takes or single.
    pub group_type: GroupType,
    /// Pack name.
    pub pack: String,
    /// Song / sound name.
    pub name: String,
    /// Kind as stored by the scanner.
    pub scanned_kind: TrackKind,
    /// Kind after applying the pack override.
    pub kind: TrackKind,
    /// The `Main` audio of a song.
    pub main_audio_id: Option<AudioId>,
    /// The location pack/name were derived from, while it exists.
    pub name_source: Option<LocationId>,
    /// Members ordered by `sort`.
    pub members: Vec<GroupMember>,
}

/// Shape rules shared by spec validation and the post-write check. `members` is `(audio, embedded)`.
fn check_shape(
    group_type: GroupType,
    main: Option<AudioId>,
    members: &[(AudioId, bool)],
) -> std::result::Result<(), &'static str> {
    if members.is_empty() {
        return Err("no members");
    }
    let mut seen = HashSet::new();
    if !members.iter().all(|(audio, _)| seen.insert(*audio)) {
        return Err("duplicate member");
    }
    match group_type {
        GroupType::Song => {
            let Some(main) = main else {
                return Err("a song needs a main audio");
            };
            if !members.iter().any(|(audio, _)| *audio == main) {
                return Err("main audio is not a member");
            }
            if members
                .iter()
                .any(|(audio, embedded)| *embedded != (*audio == main))
            {
                return Err("only the main audio of a song is embedded");
            }
        }
        GroupType::Takes => {
            if main.is_some() {
                return Err("take groups have no main audio");
            }
            if members.iter().any(|(_, embedded)| !embedded) {
                return Err("every take is embedded");
            }
        }
        GroupType::Single => {
            if main.is_some() || members.len() != 1 || !members[0].1 {
                return Err("a single is exactly one embedded member and no main audio");
            }
        }
    }
    Ok(())
}

fn validate(spec: &GroupSpec) -> Result<()> {
    let members: Vec<_> = spec
        .members
        .iter()
        .map(|m| (m.audio_id, m.embedded))
        .collect();
    check_shape(spec.group_type, spec.main_audio_id, &members)
        .map_err(|msg| StoreError::Invalid(format!("group '{}': {msg}", spec.name)))
}

/// A stored group that holds at least one member of the spec being written.
struct Holder {
    id: GroupId,
    group_type: GroupType,
    main: Option<AudioId>,
    members: HashSet<AudioId>,
}

impl Holder {
    /// Precedence: a song with a main audio outranks takes (and headless songs), which outrank
    /// singles. A group can only lose members to a spec of equal or higher rank.
    fn rank(&self) -> u8 {
        match self.group_type {
            GroupType::Song if self.main.is_some() => 2,
            GroupType::Song | GroupType::Takes => 1,
            GroupType::Single => 0,
        }
    }

    fn is_song_with_main(&self) -> bool {
        self.group_type == GroupType::Song && self.main.is_some()
    }
}

fn spec_rank(group_type: GroupType) -> u8 {
    match group_type {
        GroupType::Song => 2,
        GroupType::Takes => 1,
        GroupType::Single => 0,
    }
}

impl Store {
    /// The groups (ascending id) that hold any member of `spec`, with their full member sets.
    fn holders_of(&self, spec: &GroupSpec) -> Result<Vec<Holder>> {
        let conn = self.conn();
        let mut ids: Vec<GroupId> = Vec::new();
        {
            let mut stmt =
                conn.prepare_cached("SELECT group_id FROM group_members WHERE audio_id = ?1")?;
            for member in &spec.members {
                let held: Option<GroupId> = stmt
                    .query_row(params![member.audio_id], |row| row.get(0))
                    .optional()?;
                if let Some(group) = held
                    && !ids.contains(&group)
                {
                    ids.push(group);
                }
            }
        }
        ids.sort();
        let mut holders = Vec::with_capacity(ids.len());
        for id in ids {
            let (group_type, main) = conn.query_row(
                "SELECT type, main_audio_id FROM groups WHERE id = ?1",
                params![id],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )?;
            let members = conn
                .prepare_cached("SELECT audio_id FROM group_members WHERE group_id = ?1")?
                .query_map(params![id], |row| row.get(0))?
                .collect::<rusqlite::Result<_>>()?;
            holders.push(Holder {
                id,
                group_type,
                main,
                members,
            });
        }
        Ok(holders)
    }

    /// Create the group for `spec`, or update the existing one it belongs to. Matching is
    /// type-aware with precedence song > takes > single, so a small spec never hijacks a larger
    /// group:
    ///
    /// * a **song** is the group whose `main_audio_id` it names; failing that, the lowest group
    ///   that is not itself a song with a main and whose members are all in the spec;
    /// * **takes** join the lowest takes group sharing a member (a partial overlap grows it);
    ///   failing that, the lowest group whose members are all in the spec (a headless song or a
    ///   single);
    /// * a **single** whose audio already sits in a multi-member group, or in a song with a main,
    ///   is a no-op that returns that group; a single in a single refreshes its metadata.
    ///
    /// Pack, name and kind follow [`GroupSpec::source`]: they are written for a new group, for a
    /// group without a live source, and when the spec's source is the stored one; otherwise kept.
    ///
    /// Members are added/updated, never dropped. A spec takes members from other groups only if
    /// its rank is at least theirs, and never another song's main audio; groups emptied by the move
    /// are deleted with their star transferred. A member that stops being embedded (a take absorbed
    /// by a song) loses its embeddings. The target's final shape is re-validated
    /// ([`StoreError::Invalid`], nothing written). Returns the group id.
    ///
    /// A spec none of whose members may be placed (every audio sits in a higher-ranked group, e.g.
    /// takes naming only versions of a song that is already stored) is a no-op that returns the
    /// group holding its first member, so a caller's surrounding [`Store::atomic`] is not aborted.
    ///
    /// Known quirk: when a higher-ranked spec takes members out of a takes group, the remainder can
    /// be a takes group of a single member. A later `Single` spec for that audio refreshes it and
    /// downgrades it to a single (type `single`); a later takes spec grows it again.
    pub fn upsert_group(&self, spec: &GroupSpec) -> Result<GroupId> {
        validate(spec)?;
        self.atomic(|s| {
            let conn = s.conn();
            let holders = s.holders_of(spec)?;
            let spec_audio: HashSet<AudioId> = spec.members.iter().map(|m| m.audio_id).collect();
            if let Some(source) = spec.source {
                let audio: Option<AudioId> = conn
                    .query_row(
                        "SELECT audio_id FROM locations WHERE id = ?1",
                        params![source],
                        |row| row.get(0),
                    )
                    .optional()?;
                if !audio.is_some_and(|a| spec_audio.contains(&a)) {
                    return Err(StoreError::Invalid(format!(
                        "group '{}': source location does not hold a member",
                        spec.name
                    )));
                }
            }

            if spec.group_type == GroupType::Single
                && let Some(held) = holders.first()
                && (held.members.len() > 1 || held.is_song_with_main())
            {
                return Ok(held.id);
            }

            let absorbable =
                |h: &&Holder| !h.is_song_with_main() && h.members.is_subset(&spec_audio);
            let target = match spec.group_type {
                GroupType::Song => holders
                    .iter()
                    .find(|h| spec.main_audio_id.is_some() && h.main == spec.main_audio_id)
                    .or_else(|| holders.iter().find(absorbable)),
                GroupType::Takes => holders
                    .iter()
                    .find(|h| h.group_type == GroupType::Takes)
                    .or_else(|| holders.iter().find(absorbable)),
                GroupType::Single => holders.first(),
            }
            .map(|h| h.id);

            // Whether `m` may not move into `target` (`None` = a group yet to be created).
            let is_blocked = |m: &GroupMemberSpec, target: Option<GroupId>| {
                holders.iter().any(|h| {
                    Some(h.id) != target
                        && h.members.contains(&m.audio_id)
                        && (spec_rank(spec.group_type) < h.rank() || h.main == Some(m.audio_id))
                })
            };

            let target = match target {
                Some(id) => {
                    let live = s.live_name_source(id)?;
                    if live.is_some() && live != spec.source {
                        conn.execute(
                            "UPDATE groups SET type = ?2, main_audio_id = ?3 WHERE id = ?1",
                            params![id, spec.group_type, spec.main_audio_id],
                        )?;
                    } else {
                        conn.execute(
                            "UPDATE groups SET type = ?2, pack = ?3, name = ?4, kind = ?5,
                                main_audio_id = ?6, name_location_id = ?7 WHERE id = ?1",
                            params![
                                id,
                                spec.group_type,
                                spec.pack,
                                spec.name,
                                spec.kind,
                                spec.main_audio_id,
                                spec.source
                            ],
                        )?;
                    }
                    id
                }
                None => {
                    // Nothing could be placed in a new group: keep the holder, write nothing.
                    if spec.members.iter().all(|m| is_blocked(m, None))
                        && let Some(first) = spec.members.first()
                        && let Some(held) =
                            holders.iter().find(|h| h.members.contains(&first.audio_id))
                    {
                        return Ok(held.id);
                    }
                    conn.execute(
                        "INSERT INTO groups (type, pack, name, kind, main_audio_id, name_location_id)
                         VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                        params![
                            spec.group_type,
                            spec.pack,
                            spec.name,
                            spec.kind,
                            spec.main_audio_id,
                            spec.source
                        ],
                    )?;
                    GroupId(conn.last_insert_rowid())
                }
            };

            {
                // A member that was embedded and no longer is must not keep ranking in searches.
                let mut drop_vectors = conn.prepare_cached(
                    "DELETE FROM embeddings WHERE audio_id = ?1 AND EXISTS
                        (SELECT 1 FROM group_members WHERE audio_id = ?1 AND embedded = 1)",
                )?;
                let mut stmt = conn.prepare_cached(
                    "INSERT INTO group_members (group_id, audio_id, label, sort, embedded)
                     VALUES (?1, ?2, ?3, ?4, ?5)
                     ON CONFLICT (audio_id) DO UPDATE SET
                        group_id = excluded.group_id, label = excluded.label,
                        sort = excluded.sort, embedded = excluded.embedded",
                )?;
                for m in &spec.members {
                    if !is_blocked(m, Some(target)) {
                        if !m.embedded {
                            drop_vectors.execute(params![m.audio_id])?;
                        }
                        stmt.execute(params![target, m.audio_id, m.label, m.sort, m.embedded])?;
                    }
                }
            }

            // The group as stored now must still have a legal shape.
            let (stored_type, stored_main): (GroupType, Option<AudioId>) = conn.query_row(
                "SELECT type, main_audio_id FROM groups WHERE id = ?1",
                params![target],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )?;
            let stored: Vec<(AudioId, bool)> = conn
                .prepare_cached("SELECT audio_id, embedded FROM group_members WHERE group_id = ?1")?
                .query_map(params![target], |row| Ok((row.get(0)?, row.get(1)?)))?
                .collect::<rusqlite::Result<_>>()?;
            check_shape(stored_type, stored_main, &stored).map_err(|msg| {
                StoreError::Invalid(format!("group '{}' would become invalid: {msg}", spec.name))
            })?;

            // Other holders that were emptied by the move: keep their star on the target. A song
            // left with only its main (every version moved here: its Main changed content in
            // place) is on its way out too, so its star is copied (it stays starred itself until
            // its main is collected, in case the old Main turns up again).
            for other in holders.iter().filter(|h| h.id != target) {
                let remaining: Vec<AudioId> = conn
                    .prepare_cached("SELECT audio_id FROM group_members WHERE group_id = ?1")?
                    .query_map(params![other.id], |row| row.get(0))?
                    .collect::<rusqlite::Result<_>>()?;
                let emptied = remaining.is_empty();
                let husk = other.is_song_with_main()
                    && other.members.len() > 1
                    && remaining.len() == 1
                    && other.main == remaining.first().copied();
                if emptied || husk {
                    conn.execute(
                        "INSERT OR IGNORE INTO stars (group_id, starred_at)
                         SELECT ?2, starred_at FROM stars WHERE group_id = ?1",
                        params![other.id, target],
                    )?;
                }
                if emptied {
                    conn.execute("DELETE FROM groups WHERE id = ?1", params![other.id])?;
                }
            }
            Ok(target)
        })
    }

    /// The group's name source if it still exists and still holds a member of the group.
    fn live_name_source(&self, group: GroupId) -> Result<Option<LocationId>> {
        Ok(self
            .conn()
            .query_row(
                "SELECT g.name_location_id FROM groups g
                 JOIN locations l ON l.id = g.name_location_id
                 JOIN group_members m ON m.audio_id = l.audio_id AND m.group_id = g.id
                 WHERE g.id = ?1",
                params![group],
                |row| row.get(0),
            )
            .optional()?)
    }

    /// The group an audio belongs to, if any.
    pub fn group_of_audio(&self, audio_id: AudioId) -> Result<Option<GroupId>> {
        Ok(self
            .conn()
            .query_row(
                "SELECT group_id FROM group_members WHERE audio_id = ?1",
                params![audio_id],
                |row| row.get(0),
            )
            .optional()?)
    }

    /// Fetch a group with its members.
    pub fn get_group(&self, id: GroupId) -> Result<Option<Group>> {
        Ok(self.load_groups(Some(id))?.into_iter().next())
    }

    /// All groups with members, ordered by id.
    pub fn list_groups(&self) -> Result<Vec<Group>> {
        self.load_groups(None)
    }

    fn load_groups(&self, only: Option<GroupId>) -> Result<Vec<Group>> {
        let mut stmt = self.conn().prepare(
            "SELECT g.id, g.type, g.pack, g.name, g.kind,
                    COALESCE(o.kind, g.kind), g.main_audio_id, g.name_location_id
             FROM groups g LEFT JOIN pack_overrides o ON o.pack = g.pack
             WHERE (?1 IS NULL OR g.id = ?1) ORDER BY g.id",
        )?;
        let mut groups: Vec<Group> = stmt
            .query_map(params![only], |row| {
                Ok(Group {
                    id: row.get(0)?,
                    group_type: row.get(1)?,
                    pack: row.get(2)?,
                    name: row.get(3)?,
                    scanned_kind: row.get(4)?,
                    kind: row.get(5)?,
                    main_audio_id: row.get(6)?,
                    name_source: row.get(7)?,
                    members: Vec::new(),
                })
            })?
            .collect::<rusqlite::Result<_>>()?;

        let mut stmt = self.conn().prepare(
            "SELECT group_id, audio_id, label, sort, embedded FROM group_members
             WHERE (?1 IS NULL OR group_id = ?1) ORDER BY group_id, sort, audio_id",
        )?;
        let mut cursor = stmt.query(params![only])?;
        let mut index = 0;
        while let Some(row) = cursor.next()? {
            let group_id: GroupId = row.get(0)?;
            while index < groups.len() && groups[index].id < group_id {
                index += 1;
            }
            if let Some(group) = groups.get_mut(index).filter(|g| g.id == group_id) {
                group.members.push(GroupMember {
                    audio_id: row.get(1)?,
                    label: row.get(2)?,
                    sort: row.get(3)?,
                    embedded: row.get(4)?,
                });
            }
        }
        Ok(groups)
    }

    /// Demote songs whose main audio is gone (headless) to takes groups, or singles when one
    /// member is left, with every member embedded. Id and star are kept. Returns their ids.
    pub(crate) fn demote_headless_songs(&self) -> Result<Vec<GroupId>> {
        let conn = self.conn();
        let ids: Vec<GroupId> = conn
            .prepare_cached(
                "SELECT id FROM groups WHERE type = 'song' AND main_audio_id IS NULL
                   AND EXISTS (SELECT 1 FROM group_members m WHERE m.group_id = groups.id)
                 ORDER BY id",
            )?
            .query_map([], |row| row.get(0))?
            .collect::<rusqlite::Result<_>>()?;
        for id in &ids {
            conn.execute(
                "UPDATE group_members SET embedded = 1 WHERE group_id = ?1",
                params![id],
            )?;
            conn.execute(
                "UPDATE groups SET type = CASE
                    WHEN (SELECT COUNT(*) FROM group_members WHERE group_id = ?1) = 1
                    THEN 'single' ELSE 'takes' END
                 WHERE id = ?1",
                params![id],
            )?;
        }
        Ok(ids)
    }

    /// Delete groups that have no members left; returns their ids.
    pub(crate) fn delete_empty_groups(&self) -> Result<Vec<GroupId>> {
        let mut stmt = self.conn().prepare_cached(
            "DELETE FROM groups WHERE NOT EXISTS
                (SELECT 1 FROM group_members WHERE group_members.group_id = groups.id)
             RETURNING id",
        )?;
        let ids = stmt
            .query_map([], |row| row.get(0))?
            .collect::<rusqlite::Result<_>>()?;
        Ok(ids)
    }
}
