//! Songs (Main + versions), take groups and singles.
//!
//! Invariant: an audio belongs to at most one group (`group_members.audio_id` is UNIQUE). A group
//! is therefore found by its members, and re-submitting the same song (e.g. through a zip and an
//! extracted copy, whose audio dedupes to the same ids) yields the same group and keeps its star.

use std::collections::HashSet;

use rusqlite::{OptionalExtension, params};

use super::{AudioId, GroupId, GroupType, Result, Store, StoreError, TrackKind};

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
    /// Members ordered by `sort`.
    pub members: Vec<GroupMember>,
}

fn validate(spec: &GroupSpec) -> Result<()> {
    let bad = |msg: &str| Err(StoreError::Invalid(format!("group '{}': {msg}", spec.name)));
    if spec.members.is_empty() {
        return bad("no members");
    }
    let mut seen = HashSet::new();
    if !spec.members.iter().all(|m| seen.insert(m.audio_id)) {
        return bad("duplicate member");
    }
    match spec.group_type {
        GroupType::Song => {
            let Some(main) = spec.main_audio_id else {
                return bad("a song needs a main audio");
            };
            if !spec.members.iter().any(|m| m.audio_id == main) {
                return bad("main audio is not a member");
            }
            if spec
                .members
                .iter()
                .any(|m| m.embedded != (m.audio_id == main))
            {
                return bad("only the main audio of a song is embedded");
            }
        }
        GroupType::Takes => {
            if spec.main_audio_id.is_some() {
                return bad("take groups have no main audio");
            }
            if spec.members.iter().any(|m| !m.embedded) {
                return bad("every take is embedded");
            }
        }
        GroupType::Single => {
            if spec.main_audio_id.is_some() || spec.members.len() != 1 || !spec.members[0].embedded
            {
                return bad("a single is exactly one embedded member and no main audio");
            }
        }
    }
    Ok(())
}

impl Store {
    /// Create the group for `spec`, or update the existing one that already holds any of its
    /// members (lowest id wins if several do). Members are added/updated, never dropped; members
    /// held by other groups move to this one, and groups left empty are deleted with their star
    /// transferred. Returns the group id.
    pub fn upsert_group(&self, spec: &GroupSpec) -> Result<GroupId> {
        validate(spec)?;
        self.atomic(|s| {
            let conn = s.conn();
            let mut holders: Vec<GroupId> = Vec::new();
            {
                let mut stmt =
                    conn.prepare_cached("SELECT group_id FROM group_members WHERE audio_id = ?1")?;
                for member in &spec.members {
                    let held: Option<GroupId> = stmt
                        .query_row(params![member.audio_id], |row| row.get(0))
                        .optional()?;
                    if let Some(group) = held
                        && !holders.contains(&group)
                    {
                        holders.push(group);
                    }
                }
            }
            holders.sort();
            let target = holders.first().copied();

            // A main audio is unique across groups: release it from any other group first.
            for member in &spec.members {
                conn.execute(
                    "UPDATE groups SET main_audio_id = NULL
                     WHERE main_audio_id = ?1 AND (?2 IS NULL OR id <> ?2)",
                    params![member.audio_id, target],
                )?;
            }

            let target = match target {
                Some(id) => {
                    conn.execute(
                        "UPDATE groups SET type = ?2, pack = ?3, name = ?4, kind = ?5,
                            main_audio_id = ?6 WHERE id = ?1",
                        params![
                            id,
                            spec.group_type,
                            spec.pack,
                            spec.name,
                            spec.kind,
                            spec.main_audio_id
                        ],
                    )?;
                    id
                }
                None => {
                    conn.execute(
                        "INSERT INTO groups (type, pack, name, kind, main_audio_id)
                         VALUES (?1, ?2, ?3, ?4, ?5)",
                        params![
                            spec.group_type,
                            spec.pack,
                            spec.name,
                            spec.kind,
                            spec.main_audio_id
                        ],
                    )?;
                    GroupId(conn.last_insert_rowid())
                }
            };

            {
                let mut stmt = conn.prepare_cached(
                    "INSERT INTO group_members (group_id, audio_id, label, sort, embedded)
                     VALUES (?1, ?2, ?3, ?4, ?5)
                     ON CONFLICT (audio_id) DO UPDATE SET
                        group_id = excluded.group_id, label = excluded.label,
                        sort = excluded.sort, embedded = excluded.embedded",
                )?;
                for m in &spec.members {
                    stmt.execute(params![target, m.audio_id, m.label, m.sort, m.embedded])?;
                }
            }

            // Other holders that were emptied by the move: keep their star on the target.
            for other in holders.into_iter().filter(|g| *g != target) {
                let remaining: i64 = conn.query_row(
                    "SELECT COUNT(*) FROM group_members WHERE group_id = ?1",
                    params![other],
                    |row| row.get(0),
                )?;
                if remaining == 0 {
                    conn.execute(
                        "INSERT OR IGNORE INTO stars (group_id, starred_at)
                         SELECT ?2, starred_at FROM stars WHERE group_id = ?1",
                        params![other, target],
                    )?;
                    conn.execute("DELETE FROM groups WHERE id = ?1", params![other])?;
                }
            }
            Ok(target)
        })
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
                    COALESCE(o.kind, g.kind), g.main_audio_id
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

    /// Delete groups that have no members left; returns how many.
    pub(crate) fn delete_empty_groups(&self) -> Result<usize> {
        Ok(self.conn().execute(
            "DELETE FROM groups WHERE NOT EXISTS
                (SELECT 1 FROM group_members WHERE group_members.group_id = groups.id)",
            [],
        )?)
    }
}
